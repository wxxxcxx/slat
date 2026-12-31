use super::cleanup::{display_move_directions, restore_probe_window, rpc_window_id_is};
use super::floating::{
    capture_floating_rejection_state, require_window_absent_from_space,
    verify_floating_rejection_unchanged,
};
use super::tiled::{
    TiledDisplayMoveCycle, call_probe_rpc, display_move_parameters, require_outcome,
    run_tiled_display_move_cycle, verify_tiled_window_chain,
};
use crate::interaction_probes::wait_for_daemon_responsive;
use crate::restore_probes::{
    send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit, wait_for_live_socket,
    wait_for_log_stage,
};
use crate::*;

pub(super) const DISPLAY_DIRECTIONS: [FocusDirection; 4] = [
    FocusDirection::Left,
    FocusDirection::Right,
    FocusDirection::Up,
    FocusDirection::Down,
];

#[derive(Clone, Copy)]
pub(super) enum DisplayMoveTarget<'a> {
    Direction(FocusDirection),
    Id(&'a slat_platform_api::legacy::DisplayId),
}

#[derive(Clone, Copy)]
enum DisplayMoveProbeMode {
    Tiled,
    FloatingRejection,
}

pub(crate) fn probe_container_display_move(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    probe_display_move(desktop, window_ids, root, DisplayMoveProbeMode::Tiled)
}

pub(crate) fn probe_floating_display_move_rejection(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    probe_display_move(
        desktop,
        window_ids,
        root,
        DisplayMoveProbeMode::FloatingRejection,
    )
}

fn probe_display_move(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
    mode: DisplayMoveProbeMode,
) -> Result<ProbeOutcome, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let Some(source_display) = displays.iter().find(|display| display.is_active).cloned() else {
        return Ok(ProbeOutcome::Skipped(
            "container display move requires an active display".into(),
        ));
    };
    let Some(target_display) = displays
        .iter()
        .filter(|display| {
            !display.is_active
                && display.current_space.is_some_and(|space| {
                    display.spaces.as_ref().is_some_and(|spaces| {
                        spaces.iter().any(|candidate| {
                            candidate.id == space
                                && candidate.kind
                                    == slat_platform_api::legacy::SpaceType::UserDesktop
                        })
                    })
                })
        })
        .find(|display| {
            display_move_directions(&displays, &source_display.id, &display.id).is_some()
        })
        .cloned()
    else {
        return Ok(ProbeOutcome::Skipped(
            "container display move requires a directionally adjacent second display with a user Space"
                .into(),
        ));
    };
    let Some(source_space) = source_display.current_space else {
        return Ok(ProbeOutcome::Skipped(
            "source display has no current Space".into(),
        ));
    };
    let Some(target_space) = target_display.current_space else {
        return Ok(ProbeOutcome::Skipped(
            "target display has no current Space".into(),
        ));
    };
    if source_space == target_space {
        return Ok(ProbeOutcome::Skipped(
            "container display move requires distinct source and target Spaces".into(),
        ));
    }
    let Some((direction, restore_direction)) =
        display_move_directions(&displays, &source_display.id, &target_display.id)
    else {
        return Ok(ProbeOutcome::Skipped(
            "container display move displays have no resolvable direction".into(),
        ));
    };
    let Some((window_id, sibling_window_id)) =
        window_ids.first().copied().zip(window_ids.get(1).copied())
    else {
        return Err(ProbeFailure::Failed(
            "container display move requires two helper windows in a Window Chain".into(),
        ));
    };
    let daemon = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;
    let pre_daemon_frame = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("source tiled frame: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("source tiled frame is unreadable".into()))?;
    let probe_root = root.join("container-display-move");
    fs::create_dir_all(&probe_root)
        .map_err(|error| format!("create container display move dir: {error}"))?;
    let socket = PathBuf::from(format!(
        "/tmp/slat-display-move-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ));
    let mut child = spawn_probe_daemon_with_windows(
        &daemon,
        &[window_id, sibling_window_id],
        &probe_root,
        &socket,
    )?;

    let result = (|| -> Result<(), ProbeFailure> {
        wait_for_live_socket(&socket, Duration::from_secs(5))?;
        wait_for_log_stage(
            &probe_root.join("daemon.log"),
            "run_loop_enter",
            Duration::from_secs(3),
        )?;
        wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;

        let focused = call_probe_rpc(
            &socket,
            "display-move-focus-first",
            "focus",
            Some(serde_json::json!({"direction": "first"})),
        )?;
        if !rpc_window_id_is(&focused["focusedWindow"], window_id) {
            return Err(ProbeFailure::Failed(format!(
                "container display move could not focus the tiled helper: {focused}"
            )));
        }
        let source_tree = call_probe_rpc(&socket, "display-move-tree-source", "tree", None)?;
        verify_tiled_window_chain(
            &source_tree,
            source_space,
            &[window_id, sibling_window_id],
            window_id,
            "initial source",
        )?;

        match mode {
            DisplayMoveProbeMode::Tiled => {
                run_tiled_display_move_cycle(
                    desktop,
                    &socket,
                    window_id,
                    sibling_window_id,
                    TiledDisplayMoveCycle {
                        label: "direction",
                        target_request_id: "display-move-direction-target",
                        restore_request_id: "display-move-direction-restore",
                        target: DisplayMoveTarget::Direction(direction),
                        restore_target: DisplayMoveTarget::Direction(restore_direction),
                        source_display: &source_display,
                        target_display: &target_display,
                        daemon_log: &probe_root.join("daemon.log"),
                        source_space,
                        target_space,
                    },
                )?;
                run_tiled_display_move_cycle(
                    desktop,
                    &socket,
                    window_id,
                    sibling_window_id,
                    TiledDisplayMoveCycle {
                        label: "exact-display",
                        target_request_id: "display-move-exact-target",
                        restore_request_id: "display-move-exact-restore",
                        target: DisplayMoveTarget::Id(&target_display.id),
                        restore_target: DisplayMoveTarget::Id(&source_display.id),
                        source_display: &source_display,
                        target_display: &target_display,
                        daemon_log: &probe_root.join("daemon.log"),
                        source_space,
                        target_space,
                    },
                )?;

                let restored_tree =
                    call_probe_rpc(&socket, "display-move-tree-restored", "tree", None)?;
                verify_tiled_window_chain(
                    &restored_tree,
                    source_space,
                    &[window_id, sibling_window_id],
                    window_id,
                    "exact-display restore",
                )?;
                require_window_absent_from_space(
                    &restored_tree,
                    target_space,
                    window_id,
                    "exact-display restore",
                )?;
            }
            DisplayMoveProbeMode::FloatingRejection => {
                let toggle =
                    call_probe_rpc(&socket, "display-move-floating", "toggleFloating", None)?;
                if toggle["layer"].as_str() != Some("floating") {
                    return Err(ProbeFailure::Failed(format!(
                        "toggleFloating did not move the helper to Floating Layer: {toggle}"
                    )));
                }
                pump_main_loop(Duration::from_millis(100));
                let rejection_baseline =
                    capture_floating_rejection_state(desktop, &socket, source_space, window_id)?;

                for (label, request_id, target) in [
                    (
                        "direction",
                        "display-move-floating-direction",
                        DisplayMoveTarget::Direction(direction),
                    ),
                    (
                        "exact-display",
                        "display-move-floating-exact",
                        DisplayMoveTarget::Id(&target_display.id),
                    ),
                ] {
                    let outcome = call_probe_rpc(
                        &socket,
                        request_id,
                        "moveContainerToDisplay",
                        Some(display_move_parameters(target, true)),
                    )?;
                    require_outcome(&outcome, "requiresTilingContainer", label)?;
                    verify_floating_rejection_unchanged(
                        desktop,
                        &socket,
                        source_space,
                        window_id,
                        label,
                        &rejection_baseline,
                    )?;
                }
            }
        }

        match mode {
            DisplayMoveProbeMode::Tiled => probe_log!(
                "container_display_move=passed window:{} sibling:{} source:{} target:{} direction:{} \
                 restore_direction:{} exact_display:{} target:follow/restore source:follow/restore",
                window_id.0,
                sibling_window_id.0,
                source_space.0,
                target_space.0,
                direction.as_str(),
                restore_direction.as_str(),
                target_display.id.0,
            ),
            DisplayMoveProbeMode::FloatingRejection => probe_log!(
                "floating_display_move_rejection=passed window:{} source:{} direction:{} \
                 exact_display:{} result:requiresTilingContainer zero_side_effects",
                window_id.0,
                source_space.0,
                direction.as_str(),
                target_display.id.0,
            ),
        }
        Ok(())
    })();

    let _ = send_probe_rpc(
        &socket,
        r#"{"id":"display-move-quit","method":"quit"}"#,
        Duration::from_secs(12),
    );
    let _ = wait_for_child_exit(&mut child, Duration::from_secs(8));
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let cleanup = restore_probe_window(
        desktop,
        window_id,
        source_space,
        &source_display,
        pre_daemon_frame,
    );
    let _ = fs::remove_file(&socket);
    match (result, cleanup) {
        (Ok(()), Ok(())) => Ok(ProbeOutcome::Passed),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Err(primary), Err(cleanup)) => Err(ProbeFailure::Failed(format!(
            "{primary:?}; cleanup also failed: {cleanup:?}"
        ))),
    }
}
