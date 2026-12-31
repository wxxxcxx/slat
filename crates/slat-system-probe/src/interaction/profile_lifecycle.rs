use super::pointer::{center, post_mouse_sequence, pump_main_loop};
use super::slot_state::split_handle_placements_from_tree;
use super::tree_and_profiles::{
    current_space_id, profile_applied, profile_outcome, ratios_changed, required_profile_ratios,
    rpc_response_succeeded, stop_probe_daemon, tree_ratios, tree_window_ids,
    wait_for_daemon_responsive,
};
use crate::restore_probes::{
    send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_live_socket, wait_for_log_stage,
};
use crate::*;
use slat_platform_api::legacy::{SplitOrientation, WindowId};

pub(super) fn verify_split_handle_profile_lifecycle(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    daemon: &Path,
    probe_root: &Path,
    socket: &Path,
    child: &mut std::process::Child,
) -> Result<(), ProbeFailure> {
    let display = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("profile displays: {error}")))?
        .into_iter()
        .find(|display| display.is_active)
        .or_else(|| desktop.displays().ok()?.into_iter().next())
        .ok_or_else(|| ProbeFailure::Failed("profile probe had no display".into()))?;
    let horizontal_handle = split_handle_placements_from_tree(
        desktop,
        &send_probe_rpc(
            socket,
            r#"{"id":"handle-placement","method":"tree"}"#,
            Duration::from_secs(5),
        )?,
    )?
    .into_iter()
    .find(|placement| matches!(placement.orientation, SplitOrientation::Horizontal))
    .ok_or_else(|| ProbeFailure::Failed("profile probe had no horizontal handle".into()))?;
    let minimum_start = center(horizontal_handle.handle_rect);
    let minimum_end = Point::new(display.visible_frame.origin.x, minimum_start.y);
    post_mouse_sequence(
        minimum_start,
        minimum_end,
        minimum_end,
        CGEventFlags::empty(),
    )?;
    pump_main_loop(Duration::from_millis(250));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;

    let dragged_tree = send_probe_rpc(
        socket,
        r#"{"id":"profile-tree-before","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let profile_space = current_space_id(&dragged_tree)?;
    let dragged_profile = required_profile_ratios(probe_root, profile_space, "handle edit")?;
    let dragged_tree_ratios = tree_ratios(&dragged_tree);
    let constrained_window = tree_window_ids(&dragged_tree)
        .first()
        .copied()
        .ok_or_else(|| ProbeFailure::Failed("profile tree had no windows".into()))?;
    let minimum_width = desktop
        .size_limits(constrained_window)
        .map_err(|error| ProbeFailure::Failed(format!("profile size limits: {error}")))?
        .min_width
        .filter(|width| *width > 0.0)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "profile helper minimum width was unavailable for {constrained_window:?}"
            ))
        })?;
    let minimum_deadline = Instant::now() + Duration::from_secs(2);
    let mut minimum_frame = None;
    while Instant::now() < minimum_deadline {
        pump_main_loop(Duration::from_millis(50));
        minimum_frame = desktop
            .live_window(constrained_window)
            .map_err(|error| ProbeFailure::Failed(format!("minimum frame read: {error}")))?
            .and_then(|window| window.frame);
        if minimum_frame.is_some_and(|frame| frame.size.width + 1.0 >= minimum_width) {
            break;
        }
    }
    if dragged_profile[0] > 0.002
        || !minimum_frame.is_some_and(|frame| frame.size.width + 1.0 >= minimum_width)
    {
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "handle edit did not reach the minimum-frame boundary: ",
                "profile={dragged_profile:?} min={minimum_width} frame={minimum_frame:?}"
            ),
            dragged_profile = dragged_profile,
            minimum_width = minimum_width,
            minimum_frame = minimum_frame
        )));
    }
    let minimum_profile = dragged_profile.clone();
    let store_before_invalid = fs::read(probe_root.join("profiles.json")).map_err(|error| {
        ProbeFailure::Failed(format!("read profile before invalid ratio: {error}"))
    })?;
    let invalid_ratio = send_probe_rpc(
        socket,
        r#"{"id":"profile-invalid","method":"layout","params":{"operation":"profileSet","slot":"0","ratio":"1"}}"#,
        Duration::from_secs(5),
    )?;
    if rpc_response_succeeded(&invalid_ratio) {
        return Err(ProbeFailure::Failed(format!(
            "invalid profile ratio was accepted: {invalid_ratio}"
        )));
    }
    let store_after_invalid = fs::read(probe_root.join("profiles.json")).map_err(|error| {
        ProbeFailure::Failed(format!("read profile after invalid ratio: {error}"))
    })?;
    let tree_after_invalid = send_probe_rpc(
        socket,
        r#"{"id":"profile-tree-after-invalid","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    if store_after_invalid != store_before_invalid
        || ratios_changed(&dragged_tree_ratios, &tree_ratios(&tree_after_invalid))
    {
        return Err(ProbeFailure::Failed(
            "invalid profile ratio changed memory or persistent state".into(),
        ));
    }

    let reset = send_probe_rpc(
        socket,
        r#"{"id":"profile-reset","method":"layout","params":{"operation":"reset"}}"#,
        Duration::from_secs(5),
    )?;
    if !profile_applied(&reset) {
        return Err(ProbeFailure::Failed(format!(
            "profile reset failed: {reset}"
        )));
    }
    let reset_profile = required_profile_ratios(probe_root, profile_space, "profile reset")?;
    if reset_profile.len() != minimum_profile.len()
        || reset_profile
            .iter()
            .any(|ratio| (*ratio - slat_platform_api::legacy::DEFAULT_SLOT_RATIO).abs() > 1e-12)
    {
        return Err(ProbeFailure::Failed(format!(
            "profile reset did not fill the current profile with defaults: {reset_profile:?}"
        )));
    }

    let undo_reset = send_probe_rpc(
        socket,
        r#"{"id":"profile-undo-reset","method":"layout","params":{"operation":"undoReset"}}"#,
        Duration::from_secs(5),
    )?;
    if !profile_applied(&undo_reset)
        || required_profile_ratios(probe_root, profile_space, "undoReset")? != minimum_profile
    {
        return Err(ProbeFailure::Failed(format!(
            "undoReset did not restore the complete handle-edited profile: {undo_reset}"
        )));
    }

    let reset_before_set = send_probe_rpc(
        socket,
        r#"{"id":"profile-reset-before-set","method":"layout","params":{"operation":"reset"}}"#,
        Duration::from_secs(5),
    )?;
    if !profile_applied(&reset_before_set) {
        return Err(ProbeFailure::Failed(format!(
            "reset before profile set failed: {reset_before_set}"
        )));
    }

    let profile_set = send_probe_rpc(
        socket,
        r#"{"id":"profile-set","method":"layout","params":{"operation":"profileSet","slot":"0","ratio":"0.5"}}"#,
        Duration::from_secs(5),
    )?;
    if !profile_applied(&profile_set) {
        return Err(ProbeFailure::Failed(format!(
            "profile set failed: {profile_set}"
        )));
    }
    let persisted_set = required_profile_ratios(probe_root, profile_space, "profile set")?;
    let expected_set = minimum_profile
        .iter()
        .enumerate()
        .map(|(slot, ratio)| if slot == 0 { 0.5 } else { *ratio })
        .collect::<Vec<_>>();
    if persisted_set != expected_set {
        return Err(ProbeFailure::Failed(format!(
            "profile set changed the wrong slots: expected={expected_set:?} actual={persisted_set:?}"
        )));
    }
    let undo_after_set = send_probe_rpc(
        socket,
        r#"{"id":"profile-undo-after-set","method":"layout","params":{"operation":"undoReset"}}"#,
        Duration::from_secs(5),
    )?;
    if !profile_outcome(&undo_after_set, "noResetSnapshot") {
        return Err(ProbeFailure::Failed(format!(
            "successful profile set did not invalidate reset snapshot: {undo_after_set}"
        )));
    }

    let reset_again = send_probe_rpc(
        socket,
        r#"{"id":"profile-reset-again","method":"layout","params":{"operation":"reset"}}"#,
        Duration::from_secs(5),
    )?;
    let undo_again = send_probe_rpc(
        socket,
        r#"{"id":"profile-undo-again","method":"layout","params":{"operation":"undoReset"}}"#,
        Duration::from_secs(5),
    )?;
    if !profile_applied(&reset_again)
        || !profile_applied(&undo_again)
        || required_profile_ratios(probe_root, profile_space, "reset/undo")? != expected_set
    {
        return Err(ProbeFailure::Failed(format!(
            "repeated reset/undo did not restore the pre-reset profile: reset={reset_again} undo={undo_again}"
        )));
    }
    let persisted_tree = send_probe_rpc(
        socket,
        r#"{"id":"profile-tree-persisted","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let persisted_tree_ratios = tree_ratios(&persisted_tree);
    probe_log!(
        "real_daemon_profile_lifecycle=pass invalid:unchanged reset:defaults undo:restored set:invalidatedReset"
    );

    stop_probe_daemon(socket, child);
    *child = spawn_probe_daemon_with_windows(daemon, window_ids, probe_root, socket)?;
    wait_for_live_socket(socket, Duration::from_secs(5))?;
    wait_for_log_stage(
        &probe_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(5),
    )?;
    pump_main_loop(Duration::from_millis(500));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;
    let restarted_tree = send_probe_rpc(
        socket,
        r#"{"id":"profile-tree-restarted","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    if required_profile_ratios(probe_root, profile_space, "daemon restart")? != expected_set
        || ratios_changed(&persisted_tree_ratios, &tree_ratios(&restarted_tree))
    {
        return Err(ProbeFailure::Failed(format!(
            "profile did not survive daemon restart: expected={expected_set:?} tree={restarted_tree}"
        )));
    }
    let undo_after_restart = send_probe_rpc(
        socket,
        r#"{"id":"profile-undo-after-restart","method":"layout","params":{"operation":"undoReset"}}"#,
        Duration::from_secs(5),
    )?;
    if !profile_outcome(&undo_after_restart, "noResetSnapshot") {
        return Err(ProbeFailure::Failed(format!(
            "daemon restart preserved an in-memory undo snapshot: {undo_after_restart}"
        )));
    }
    probe_log!("real_daemon_profile_restart=pass ratios:{expected_set:?} undo:noResetSnapshot");
    Ok(())
}
