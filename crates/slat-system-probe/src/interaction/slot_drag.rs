use super::backdrop_contract::{verify_idle_layer_contract, verify_slot_drag_backdrop_contract};
use super::overlay_hit::assert_no_probe_overlay;
use super::pointer::{center, post_mouse_event, post_mouse_sequence, pump_main_loop};
use super::slot_state::{
    describe_slots, focused_window_id, layout_transition_animation_from_config,
    observe_slot_states, slot_handle_placement_from_tree, wait_for_helper_frames_settled,
    wait_for_stable_chain,
};
use super::tree_and_profiles::{
    current_space_id, profile_applied, ratios_changed, required_profile_ratios, stop_probe_daemon,
    tree_ratios, tree_window_ids, wait_for_daemon_responsive,
};
use crate::focus_floating_probes::live_frame;
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_live_socket,
    wait_for_log_stage,
};
use crate::*;
use slat_platform_api::legacy::{ProcessId, WindowId};

/// The three resizable helper windows the Slot Drag fixture tiles.
///
/// The AppKit helper also creates a non-resizable "Fixed Floating Window" for
/// the floating-layer cases. That window has no `Resizable` style mask, so the
/// daemon classifies it `Floating` and it can never join the three-Slot Window
/// Chain the runbook's RM-INPUT-002 method describes. Passing it to the fixture
/// leaves a window that is always floating and can own focus, so the case can
/// never settle into one stable chain of three leaves.
const SLOT_DRAG_WINDOW_COUNT: usize = 3;
/// Margin over the 80 ms enter delay so the dwell is unambiguous even with a
/// slow event pump.
const SLOT_DWELL_MARGIN_MS: u64 = 120;

/// The helper window ids an RM-INPUT-002 fixture may manage, plus the ones the
/// runbook's three-Slot fixture deliberately leaves out.
#[derive(Debug)]
pub(super) struct SlotDragFixture<'a> {
    pub(super) tiled: &'a [WindowId],
    pub(super) excluded: &'a [WindowId],
}

pub(super) fn slot_drag_fixture(
    window_ids: &[WindowId],
) -> Result<SlotDragFixture<'_>, ProbeFailure> {
    if window_ids.len() < SLOT_DRAG_WINDOW_COUNT {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag probe needs three tiled helper windows, got {window_ids:?}"
        )));
    }
    Ok(SlotDragFixture {
        tiled: &window_ids[..SLOT_DRAG_WINDOW_COUNT],
        excluded: &window_ids[SLOT_DRAG_WINDOW_COUNT..],
    })
}

/// `RM-INPUT-002`: prove the real production daemon swaps exactly the source
/// and target Slot contents from the Slot Drag Handle, keeps focus on the
/// source WindowID and the Slot Profile unchanged, and performs exactly one
/// interactive layout. Every missing fact is a failure, never a pass.
pub(crate) fn probe_slot_drag_swap(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<(), ProbeFailure> {
    let fixture = slot_drag_fixture(window_ids)?;
    let window_ids = fixture.tiled;
    if !fixture.excluded.is_empty() {
        probe_log!(
            concat!(
                "real_daemon_slot_drag_fixture tiled:{window_ids:?} excluded:{:?} ",
                "reason:the trailing helper window is the Fixed Floating Window ",
                "(no Resizable style mask), so the daemon classifies it Floating ",
                "and it never joins the three-Slot Window Chain"
            ),
            fixture.excluded,
            window_ids = window_ids
        );
    }
    verify_slot_drag_backdrop_contract()?;
    verify_idle_layer_contract()?;
    let daemon = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("slot-drag-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| ProbeFailure::Failed(format!("create Slot Drag daemon dir: {error}")))?;
    fs::write(probe_root.join("config.toml"), "keys = []\n")
        .map_err(|error| ProbeFailure::Failed(format!("write Slot Drag daemon config: {error}")))?;
    let socket = probe_socket_path("slot-drag");
    let mut child = spawn_probe_daemon_with_windows(&daemon, window_ids, &probe_root, &socket)?;
    let probe_result = run_slot_drag_swap(desktop, window_ids, &probe_root, &socket, &mut child);
    stop_probe_daemon(&socket, &mut child);
    probe_result
}

fn run_slot_drag_swap(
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

    // The helper moves, resizes, minimizes, restores, hides, and unhides its
    // first window during its first ~3.1s. Wait for two identical daemon
    // snapshots so the drag starts from settled topology rather than racing a
    // scheduled helper animation.
    wait_for_stable_chain(socket, window_ids)?;
    let profile_seeded = send_probe_rpc(
        socket,
        concat!(
            r#"{"id":"slot-drag-profile-seed","method":"layout","#,
            r#""params":{"operation":"profileSet","slot":"0","ratio":"0.37"}}"#
        ),
        Duration::from_secs(5),
    )?;
    if !profile_applied(&profile_seeded) {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag probe could not seed a persisted Slot Profile: {profile_seeded}"
        )));
    }
    let tree = wait_for_stable_chain(socket, window_ids)?;
    wait_for_helper_frames_settled(desktop, window_ids)?;
    let chain_before = tree_window_ids(&tree);
    if chain_before.len() != window_ids.len() {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag fixture expected {} leaves, got {chain_before:?}; tree={tree}",
            window_ids.len()
        )));
    }
    let source = focused_window_id(socket)?;
    let source_index = chain_before
        .iter()
        .position(|window_id| *window_id == source)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "focused WindowID #{} was absent from the Window Chain {chain_before:?}",
                source.0
            ))
        })?;
    let target_index = (0..chain_before.len())
        .find(|index| *index != source_index)
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag fixture had no target Slot".into()))?;
    let target = chain_before[target_index];

    let slots = observe_slot_states(desktop, &tree, &chain_before)?;
    probe_log!(
        "real_daemon_slot_drag_slots {}",
        describe_slots(&slots, source, source_index)
    );
    let degraded = slots
        .iter()
        .filter(|slot| !slot.is_real())
        .collect::<Vec<_>>();
    if !degraded.is_empty() {
        let names = degraded
            .iter()
            .map(|slot| {
                format!(
                    "Slot {} (window #{}, height {:.1}, state {})",
                    slot.slot,
                    slot.window.0,
                    slot.slot_rect.size.height,
                    slot.state_label()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "Slot Drag fixture precondition failed: {names} cannot host its real window, ",
                "so this is not the three-real-Slot chain RM-INPUT-002 describes; ",
                "focus #{} sits in Slot {}; all Slots: {}"
            ),
            source.0,
            source_index,
            describe_slots(&slots, source, source_index),
            names = names
        )));
    }

    let handle = slot_handle_placement_from_tree(desktop, &tree, as_logical(source))?;
    let source_frame = live_frame(desktop, source, "source")?;
    // ADR-0038 §4: the Underlay that carries the handle sits below real
    // windows, so the press must land on the handle's uncovered strip — the
    // pixels outside the source Slot's own window. The other half stays over
    // the source window, which is what keeps the handle attached to the Slot
    // it names, but those pixels are delivered to the window, not to Slat.
    let handle_click = handle.click_point().ok_or_else(|| {
        ProbeFailure::Failed(format!(
            concat!(
                "Slot Drag Handle {:?} keeps no pixel outside the focused Slot ",
                "#{}(frame {:?}), so no click can reach the Underlay"
            ),
            handle.handle_rect, source.0, source_frame
        ))
    })?;
    if source_frame.contains(handle_click) {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag Handle click point {handle_click:?} is still covered by the source Slot #{}(frame {:?})",
            source.0, source_frame
        )));
    }
    // ADR-0043 amendment: the handle rides the gap just above the focused
    // Slot's top edge, horizontally centred on the Slot and covering none of
    // its content. The old straddle-the-edge attachment check is obsolete.
    let handle_rect = handle.handle_rect;
    let slot_rect = handle.slot_rect;
    let handle_center_x = handle_rect.origin.x + handle_rect.size.width / 2.0;
    let slot_center_x = slot_rect.origin.x + slot_rect.size.width / 2.0;
    let handle_bottom = handle_rect.origin.y + handle_rect.size.height;
    let handle_right = handle_rect.origin.x + handle_rect.size.width;
    let slot_right = slot_rect.origin.x + slot_rect.size.width;
    let top_centred = (handle_center_x - slot_center_x).abs() <= 1.0
        && handle_rect.origin.x >= slot_rect.origin.x - 0.5
        && handle_right <= slot_right + 0.5
        && handle_bottom <= slot_rect.origin.y + 0.5;
    if !top_centred {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag Handle {:?} is not horizontally centred above the focused Slot #{}(slot {:?}, frame {:?})",
            handle.handle_rect, source.0, slot_rect, source_frame
        )));
    }
    for window_id in window_ids {
        if *window_id == source {
            continue;
        }
        let neighbour = live_frame(desktop, *window_id, "Slot Drag handle neighbour")?;
        if neighbour.contains(handle_click) {
            return Err(ProbeFailure::Failed(format!(
                "Slot Drag Handle click point {handle_click:?} is covered by tiled window #{}(frame {neighbour:?})",
                window_id.0
            )));
        }
    }
    let target_frame = live_frame(desktop, target, "target")?;

    let ratios_before = tree_ratios(&tree);
    let space = current_space_id(&tree)?;
    let profile_before = required_profile_ratios(probe_root, space, "Slot Drag profile seed")?;
    let log_path = probe_root.join("daemon.log");
    let log_offset = fs::metadata(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("stat Slot Drag daemon log: {error}")))?
        .len() as usize;

    let target_center = center(target_frame);
    // ADR-0043 §5: the handle only exists on the Floating Overlay while the
    // daemon's reveal machine shows it, and the reveal needs a real pointer
    // dwell (enter delay ≈80 ms) inside the handle's visible difference
    // before the synthetic mouse-down. Without the dwell the click falls
    // through the mouse-transparent panel and the gesture never arms.
    post_mouse_event(CGEventType::MouseMoved, handle_click, CGEventFlags::empty())?;
    thread::sleep(
        slat_platform_api::legacy::SLOT_DRAG_HANDLE_ENTER_DELAY
            + Duration::from_millis(SLOT_DWELL_MARGIN_MS),
    );
    pump_main_loop(Duration::from_millis(50));
    probe_log!(
        "slot_handle_hover_dwell point:{handle_click:?} delay_ms:{}",
        slat_platform_api::legacy::SLOT_DRAG_HANDLE_ENTER_DELAY.as_millis()
    );
    post_mouse_sequence(
        handle_click,
        target_center,
        target_center,
        CGEventFlags::empty(),
    )?;

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut after_tree = String::new();
    let mut chain_after = Vec::new();
    let mut swapped = false;
    while Instant::now() < deadline {
        pump_main_loop(Duration::from_millis(50));
        after_tree = send_probe_rpc(
            socket,
            r#"{"id":"slot-drag-tree-after","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        chain_after = tree_window_ids(&after_tree);
        swapped = chain_after.get(source_index) == Some(&target)
            && chain_after.get(target_index) == Some(&source);
        if swapped {
            break;
        }
    }
    let daemon_log = fs::read_to_string(&log_path).unwrap_or_default();
    if !swapped {
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "real daemon did not swap source #{} with target #{} from the Slot Drag Handle: ",
                "before={chain_before:?} after={chain_after:?}; tree={after_tree}; ",
                "daemon_log={daemon_log}"
            ),
            source.0,
            target.0,
            chain_before = chain_before,
            chain_after = chain_after,
            after_tree = after_tree,
            daemon_log = daemon_log
        )));
    }
    if chain_after.len() != chain_before.len()
        || chain_after
            .iter()
            .zip(&chain_before)
            .enumerate()
            .any(|(index, (after, before))| {
                index != source_index && index != target_index && after != before
            })
    {
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "Slot Drag changed Window Chain members outside the source/target Slots: ",
                "before={chain_before:?} after={chain_after:?}"
            ),
            chain_before = chain_before,
            chain_after = chain_after
        )));
    }

    pump_main_loop(Duration::from_millis(300));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;
    let focus_after = focused_window_id(socket)?;
    if focus_after != source {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag moved focus to #{} instead of keeping the dragged source #{}",
            focus_after.0, source.0
        )));
    }
    let ratios_after = tree_ratios(&after_tree);
    if ratios_changed(&ratios_before, &ratios_after) {
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "Slot Drag changed Slot Profile geometry: ",
                "before={ratios_before:?} after={ratios_after:?}; tree={after_tree}"
            ),
            ratios_before = ratios_before,
            ratios_after = ratios_after,
            after_tree = after_tree
        )));
    }
    let profile_after = required_profile_ratios(probe_root, space, "Slot Drag after swap")?;
    if profile_after != profile_before {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag changed the persisted Slot Profile: before={profile_before:?} after={profile_after:?}"
        )));
    }

    let appended = fs::read(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("read Slot Drag daemon log: {error}")))?;
    let appended = appended.get(log_offset..).unwrap_or_default();
    let appended = String::from_utf8_lossy(appended);
    let layouts = appended
        .matches("\"message\":\"probe interactive layout\"")
        .count();
    if layouts != 1 {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag commit performed {layouts} interactive layouts instead of exactly one; appended_log={appended}"
        )));
    }
    // The commit's presentation depends on the transition switch: with the
    // animation on, the two swapped windows begin stand-in timelines
    // (written=0, begins=2); with `layoutTransitionAnimation=false` they are
    // written instantly (written=2). Read the switch from the config the
    // daemon loaded and require exactly its shape — accepting either shape
    // would let a lost animation pass silently.
    let probe_fields = appended
        .lines()
        .filter(|line| line.contains("\"message\":\"probe interactive layout\""))
        .filter_map(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .ok()?
                .get("fields")?
                .as_object()
                .cloned()
        })
        .next()
        .unwrap_or_default();
    let parse_field = |name: &str| -> usize {
        probe_fields
            .get(name)
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| raw.parse::<usize>().ok())
            .unwrap_or(0)
    };
    let written = parse_field("written");
    let begins = parse_field("begins");
    let presented = (written, begins);
    let transition_animation = layout_transition_animation_from_config(probe_root)?;
    // The lifted source is write-through on MouseUp (1 written); the target
    // begins its transition when animation is enabled, or is written too when
    // animation is disabled.
    let expected = if transition_animation { (1, 1) } else { (2, 0) };
    if presented != expected {
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "Slot Drag commit presented {presented:?} (written, begins) but ",
                "layoutTransitionAnimation={transition_animation} requires {expected:?}; ",
                "appended_log={appended}"
            ),
            presented = presented,
            transition_animation = transition_animation,
            expected = expected,
            appended = appended
        )));
    }
    let pointer_events = appended
        .matches("\"message\":\"probe pointer event\"")
        .count();
    if pointer_events < 3 {
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "Slot Drag probe observed {pointer_events} daemon pointer events ",
                "instead of down/drag/up; appended_log={appended}"
            ),
            pointer_events = pointer_events,
            appended = appended
        )));
    }
    assert_no_probe_overlay(desktop, daemon_pid, target_center)?;
    probe_log!(
        concat!(
            "real_daemon_slot_drag=pass source:{} target:{} focus:{} ",
            "ratios_unchanged:true profile_unchanged:true interactive_layouts:{layouts} ",
            "written:{written} begins:{begins} pointer_events:{pointer_events}"
        ),
        source.0,
        target.0,
        focus_after.0,
        layouts = layouts,
        written = written,
        begins = begins,
        pointer_events = pointer_events
    );
    Ok(())
}
