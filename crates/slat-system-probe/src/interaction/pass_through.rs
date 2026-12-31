use super::overlay_hit::assert_no_probe_overlay;
use super::pointer::{center, post_mouse_drag_hold_async, pump_main_loop, titlebar_point};
use super::slot_state::{
    focused_window_id, slot_handle_placement_from_tree, wait_for_stable_chain,
};
use super::tree_and_profiles::{
    current_space_id, effective_profile_ratios, ratios_changed, stop_probe_daemon, tree_ratios,
    tree_window_ids, wait_for_daemon_responsive,
};
use crate::focus_floating_probes::live_frame;
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_live_socket,
    wait_for_log_stage,
};
use crate::*;
use slat_platform_api::legacy::{ProcessId, WindowId};

/// `RM-INPUT-001`: prove ordinary native titlebar and content drags stay
/// application/macOS input. A held drag through another Slot creates no Slot
/// Drag snapshot or feedback, leaves the Window Chain and Slot Profile alone,
/// and never performs an interactive layout; no daemon-owned normal or
/// floating overlay appears over the pass-through target.
pub(crate) fn probe_native_input_pass_through(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "native input probe needs three helper windows, got {window_ids:?}"
        )));
    }
    let daemon = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("native-input-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| ProbeFailure::Failed(format!("create native input dir: {error}")))?;
    fs::write(probe_root.join("config.toml"), "keys = []\n")
        .map_err(|error| ProbeFailure::Failed(format!("write native input config: {error}")))?;
    let socket = probe_socket_path("native-input");
    let mut child = spawn_probe_daemon_with_windows(&daemon, window_ids, &probe_root, &socket)?;
    let probe_result =
        run_native_input_pass_through(desktop, window_ids, &probe_root, &socket, &mut child);
    stop_probe_daemon(&socket, &mut child);
    probe_result
}

fn run_native_input_pass_through(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    probe_root: &Path,
    socket: &Path,
    child: &mut std::process::Child,
) -> Result<(), ProbeFailure> {
    wait_for_live_socket(socket, Duration::from_secs(5))?;
    wait_for_log_stage(
        &probe_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(5),
    )?;
    pump_main_loop(Duration::from_millis(350));
    let daemon_pid = ProcessId(child.id() as i32);
    pump_main_loop(Duration::from_millis(750));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;
    let tree = wait_for_stable_chain(socket, window_ids)?;
    let chain_before = tree_window_ids(&tree);
    if chain_before.len() != window_ids.len() {
        return Err(ProbeFailure::Failed(format!(
            "native input fixture expected {} leaves, got {chain_before:?}; tree={tree}",
            window_ids.len()
        )));
    }
    let ratios_before = tree_ratios(&tree);
    let space = current_space_id(&tree)?;
    let profile_before = effective_profile_ratios(probe_root, space, chain_before.len())?;
    let source = focused_window_id(socket)?;
    let target = chain_before
        .iter()
        .copied()
        .find(|window_id| *window_id != source)
        .ok_or_else(|| ProbeFailure::Failed("native input fixture had no target Slot".into()))?;
    let source_frame = live_frame(desktop, source, "native source")?;
    let target_frame = live_frame(desktop, target, "native target")?;
    let log_path = probe_root.join("daemon.log");
    let log_offset = fs::metadata(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("stat native input log: {error}")))?
        .len() as usize;

    let starts = [
        ("titlebar", titlebar_point(source_frame)),
        ("content", center(source_frame)),
    ];
    let target_center = center(target_frame);
    for (label, start) in starts {
        let handle = slot_handle_placement_from_tree(desktop, &tree, as_logical(source))?;
        if handle.handle_rect.contains(start) {
            return Err(ProbeFailure::Failed(format!(
                concat!(
                    "native {label} start {start:?} landed on the Slot Drag Handle {:?}; ",
                    "the probe would not prove native pass-through"
                ),
                handle.handle_rect,
                label = label,
                start = start
            )));
        }
        let (poster, dragged_rx, release_tx) =
            post_mouse_drag_hold_async(start, target_center, target_center, CGEventFlags::empty());
        dragged_rx
            .recv_timeout(Duration::from_secs(4))
            .map_err(|error| {
                ProbeFailure::Failed(format!(
                    "native {label} drag never reached its target: {error}"
                ))
            })?;
        pump_main_loop(Duration::from_millis(150));
        let held_tree = send_probe_rpc(
            socket,
            r#"{"id":"native-input-held","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        if tree_window_ids(&held_tree) != chain_before
            || ratios_changed(&ratios_before, &tree_ratios(&held_tree))
        {
            let _ = release_tx.send(());
            let _ = poster.join();
            return Err(ProbeFailure::Failed(format!(
                concat!(
                    "native {label} drag changed the Window Chain or Slot Profile while held: ",
                    "before={chain_before:?} tree={held_tree}"
                ),
                label = label,
                chain_before = chain_before,
                held_tree = held_tree
            )));
        }
        let _ = release_tx.send(());
        let released_at = poster
            .join()
            .map_err(|_| ProbeFailure::Failed(format!("native {label} drag poster panicked")))?;
        let settle_deadline = released_at + Duration::from_millis(700);
        while Instant::now() < settle_deadline {
            pump_main_loop(Duration::from_millis(50));
        }
        let after_tree = send_probe_rpc(
            socket,
            r#"{"id":"native-input-after","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        if tree_window_ids(&after_tree) != chain_before
            || ratios_changed(&ratios_before, &tree_ratios(&after_tree))
        {
            return Err(ProbeFailure::Failed(format!(
                concat!(
                    "native {label} drag changed the Window Chain or Slot Profile: ",
                    "before={chain_before:?} after_tree={after_tree}"
                ),
                label = label,
                chain_before = chain_before,
                after_tree = after_tree
            )));
        }
        assert_no_probe_overlay(desktop, daemon_pid, target_center)?;
    }

    let focus_after = focused_window_id(socket)?;
    if focus_after != source {
        return Err(ProbeFailure::Failed(format!(
            "native pass-through moved Slat focus to #{} instead of leaving #{}",
            focus_after.0, source.0
        )));
    }
    let profile_after = effective_profile_ratios(probe_root, space, chain_before.len())?;
    if profile_after != profile_before {
        return Err(ProbeFailure::Failed(format!(
            "native pass-through changed the persisted Slot Profile: before={profile_before:?} after={profile_after:?}"
        )));
    }

    let appended = fs::read(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("read native input log: {error}")))?;
    let appended = appended.get(log_offset..).unwrap_or_default();
    let appended = String::from_utf8_lossy(appended);
    let layouts = appended
        .matches("\"message\":\"probe interactive layout\"")
        .count();
    if layouts != 0 {
        return Err(ProbeFailure::Failed(format!(
            "native pass-through performed {layouts} interactive layouts; appended_log={appended}"
        )));
    }
    let unowned = appended
        .lines()
        .filter(|line| line.contains("\"message\":\"probe pointer event\""))
        .filter(|line| {
            line.contains("\"slot_drag_active\":\"true\"") || line.contains("\"active\":\"true\"")
        })
        .count();
    if unowned != 0 {
        return Err(ProbeFailure::Failed(format!(
            "native pass-through armed {unowned} Slat pointer interactions; appended_log={appended}"
        )));
    }
    probe_log!(
        concat!(
            "real_daemon_native_pass_through=pass source:{} target:{} titlebar:true ",
            "content:true held_chain_unchanged:true tree_unchanged:true ratios_unchanged:true ",
            "profile_unchanged:true interactive_layouts:0"
        ),
        source.0,
        target.0
    );
    Ok(())
}
