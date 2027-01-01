use super::backdrop_contract::{verify_idle_layer_contract, verify_slot_drag_backdrop_contract};
use super::pointer::{post_mouse_event, post_mouse_sequence, pump_main_loop};
use super::slot_state::split_handle_placements_from_tree;
use super::tree_and_profiles::{
    ratios_changed, stop_probe_daemon, tree_ratios, wait_for_daemon_responsive,
};
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_live_socket,
    wait_for_log_stage,
};
use crate::*;
use slat_core::SplitOrientation;
use slat_platform_api::legacy::{SplitHandlePlacement, WindowId};

/// Pick a point on the split handle's long axis away from the centre, where a
/// child Slot's top-centred Slot Drag Handle can overlap a vertical divider.
fn split_handle_drag_point(
    placement: &SplitHandlePlacement,
    vertical_split: bool,
) -> slat_platform_api::legacy::Point {
    let rect = placement.handle_rect;
    if vertical_split {
        slat_platform_api::legacy::Point::new(
            rect.origin.x + rect.size.width * 0.25,
            rect.origin.y + rect.size.height / 2.0,
        )
    } else {
        slat_platform_api::legacy::Point::new(
            rect.origin.x + rect.size.width / 2.0,
            rect.origin.y + rect.size.height * 0.25,
        )
    }
}

pub(crate) fn probe_split_handle_profile_lifecycle(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "split-handle profile probe needs three helper windows, got {window_ids:?}"
        )));
    }
    probe_real_daemon_interactions(desktop, &window_ids[..3], pointer_events, root, true)
}

pub(super) fn probe_real_daemon_interactions(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    _pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
    profile_lifecycle: bool,
) -> Result<(), ProbeFailure> {
    verify_slot_drag_backdrop_contract()?;
    verify_idle_layer_contract()?;
    let daemon = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("split-handle-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| ProbeFailure::Failed(format!("create handle daemon dir: {error}")))?;
    fs::write(probe_root.join("config.toml"), "keys = []\n")
        .map_err(|error| ProbeFailure::Failed(format!("write handle daemon config: {error}")))?;
    let socket = probe_socket_path("split-handle");
    let mut child = spawn_probe_daemon_with_windows(&daemon, window_ids, &probe_root, &socket)?;
    wait_for_live_socket(&socket, Duration::from_secs(5))?;
    wait_for_log_stage(
        &probe_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(5),
    )?;
    pump_main_loop(Duration::from_millis(350));

    // Handles are Underlay panel layers now, so their rectangles come from the
    // same tree geometry the daemon lays out, not from a window inventory.
    let read_placements = || -> Result<Vec<SplitHandlePlacement>, ProbeFailure> {
        let tree = send_probe_rpc(
            &socket,
            r#"{"id":"handle-placement","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        split_handle_placements_from_tree(desktop, &tree)
    };

    pump_main_loop(Duration::from_millis(750));
    wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;

    let mut verified = Vec::new();
    for vertical_split in [false, true] {
        let frame_deadline = Instant::now() + Duration::from_secs(5);
        let mut selected = None;
        while Instant::now() < frame_deadline {
            pump_main_loop(Duration::from_millis(100));
            selected = read_placements()?.into_iter().find(|placement| {
                matches!(placement.orientation, SplitOrientation::Vertical) == vertical_split
            });
            if selected.is_some() {
                break;
            }
        }
        let Some(placement) = selected else {
            continue;
        };
        let start = split_handle_drag_point(&placement, vertical_split);
        let end = if vertical_split {
            Point::new(start.x, start.y + 80.0)
        } else {
            Point::new(start.x + 80.0, start.y)
        };
        let before = send_probe_rpc(
            &socket,
            r#"{"id":"handle-tree-before","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        let before_ratios = tree_ratios(&before);
        if before_ratios.is_empty() {
            return Err(ProbeFailure::Failed(format!(
                "handle daemon tree had no ratios: {before}"
            )));
        }
        probe_log!(
            "real_daemon_handle_selection split:{}:{} orientation:{} frame:{:?} start:{start:?}",
            placement.split_id.0,
            placement.left_child_index,
            if vertical_split {
                "vertical"
            } else {
                "horizontal"
            },
            placement.handle_rect
        );

        // ADR-0045: an idle Split Divider contributes no input shape, so the
        // pointer must hover the handle first; the reveal then installs the
        // Overlay's shape and the synthetic click reaches Slat as a Local event.
        post_mouse_event(CGEventType::MouseMoved, start, CGEventFlags::empty())?;
        pump_main_loop(Duration::from_millis(120));
        post_mouse_sequence(start, end, end, CGEventFlags::empty())?;

        // Re-derive the same boundary from the post-drag tree; the handle
        // moved with the ratio, and the second drag starts from its new rect.
        let moved_deadline = Instant::now() + Duration::from_secs(1);
        let mut moved_placement = None;
        while Instant::now() < moved_deadline {
            pump_main_loop(Duration::from_millis(25));
            let tree = send_probe_rpc(
                &socket,
                r#"{"id":"handle-tree-moved","method":"tree"}"#,
                Duration::from_secs(5),
            )?;
            moved_placement = split_handle_placements_from_tree(desktop, &tree)?
                .into_iter()
                .find(|candidate| {
                    candidate.split_id == placement.split_id
                        && candidate.left_child_index == placement.left_child_index
                });
            if moved_placement.is_some() {
                break;
            }
        }
        let second_start = moved_placement
            .map(|placement| split_handle_drag_point(&placement, vertical_split))
            .ok_or_else(|| {
                ProbeFailure::Failed(format!(
                    "handle did not survive its first drag: orientation={} start={start:?} end={end:?}",
                    if vertical_split { "vertical" } else { "horizontal" }
                ))
            })?;
        wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;
        let second_end = if vertical_split {
            Point::new(second_start.x, second_start.y + 80.0)
        } else {
            Point::new(second_start.x + 80.0, second_start.y)
        };
        post_mouse_event(CGEventType::MouseMoved, second_start, CGEventFlags::empty())?;
        pump_main_loop(Duration::from_millis(120));
        let second_started = Instant::now();
        post_mouse_sequence(second_start, second_end, second_end, CGEventFlags::empty())?;
        let deadline = second_started + Duration::from_secs(3);
        let mut after_ratios = before_ratios.clone();
        let mut after = String::new();
        while Instant::now() < deadline {
            pump_main_loop(Duration::from_millis(50));
            after = send_probe_rpc(
                &socket,
                r#"{"id":"handle-tree-after","method":"tree"}"#,
                Duration::from_secs(5),
            )?;
            after_ratios = tree_ratios(&after);
            if ratios_changed(&before_ratios, &after_ratios) {
                break;
            }
        }
        let second_latency = second_started.elapsed();
        if !ratios_changed(&before_ratios, &after_ratios) {
            let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
            return Err(ProbeFailure::Failed(format!(
                concat!(
                    "real daemon handle drag did not change ratio: orientation={} ",
                    "before={before_ratios:?} after={after_ratios:?}; ",
                    "before_tree={before}; after_tree={after}; daemon_log={daemon_log}"
                ),
                if vertical_split {
                    "vertical"
                } else {
                    "horizontal"
                },
                before_ratios = before_ratios,
                after_ratios = after_ratios,
                before = before,
                after = after,
                daemon_log = daemon_log
            )));
        }
        let changed_ratio = before_ratios
            .iter()
            .zip(&after_ratios)
            .enumerate()
            .find(|(_, (before, after))| (*after - *before).abs() > 0.001)
            .map(|(index, (before, after))| (index, after - before));
        if !changed_ratio.is_some_and(|(_, delta)| delta > 0.06) {
            let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
            return Err(ProbeFailure::Failed(format!(
                concat!(
                    "real daemon did not apply both consecutive handle drags: ",
                    "orientation={} first_start={start:?} first_end={end:?} ",
                    "second_start={second_start:?} second_end={second_end:?} ",
                    "changed_ratio={changed_ratio:?}; before_tree={before}; ",
                    "after_tree={after}; daemon_log={daemon_log}"
                ),
                if vertical_split {
                    "vertical"
                } else {
                    "horizontal"
                },
                start = start,
                end = end,
                second_start = second_start,
                second_end = second_end,
                changed_ratio = changed_ratio,
                before = before,
                after = after,
                daemon_log = daemon_log
            )));
        }
        if second_latency > Duration::from_millis(500) {
            let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
            return Err(ProbeFailure::Failed(format!(
                concat!(
                    "second handle drag was delayed: orientation={} latency={second_latency:?}; ",
                    "before_tree={before}; after_tree={after}; daemon_log={daemon_log}"
                ),
                if vertical_split {
                    "vertical"
                } else {
                    "horizontal"
                },
                second_latency = second_latency,
                before = before,
                after = after,
                daemon_log = daemon_log
            )));
        }
        probe_log!(
            concat!(
                "real_daemon_split_handle_drag=pass split:{}:{} orientation:{} ",
                "consecutive:2 changed_ratio:{:?} latency:{second_latency:?} ",
                "ratios:{before_ratios:?}->{after_ratios:?}"
            ),
            placement.split_id.0,
            placement.left_child_index,
            if vertical_split {
                "vertical"
            } else {
                "horizontal"
            },
            changed_ratio,
            second_latency = second_latency,
            before_ratios = before_ratios,
            after_ratios = after_ratios
        );
        verified.push(if vertical_split {
            "vertical"
        } else {
            "horizontal"
        });
    }

    if !verified.contains(&"horizontal") || !verified.contains(&"vertical") {
        let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "real daemon handle probe did not verify both orientations: verified={verified:?}; daemon_log={daemon_log}"
        )));
    }

    if profile_lifecycle {
        super::profile_lifecycle::verify_split_handle_profile_lifecycle(
            desktop,
            window_ids,
            &daemon,
            &probe_root,
            &socket,
            &mut child,
        )?;
    }
    stop_probe_daemon(&socket, &mut child);
    Ok(())
}
