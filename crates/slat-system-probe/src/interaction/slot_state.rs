use super::pointer::pump_main_loop;
use super::tree_and_profiles::{tree_ratios, tree_window_ids};
use crate::focus_floating_probes::live_frame;
use crate::restore_probes::send_probe_rpc;
use crate::*;
use slat_core::{LayoutConfig, SlotDragState};
use slat_platform_api::legacy::{
    ContainerId, ContainerNode, ContainerTree, InteractionPresentationSpec,
    SlotDragHandlePlacement, SlotDragStateExt, SpaceId, SplitHandlePlacement, SplitOrientation,
    WindowId, WindowTileState, evaluate_window_state_with_frame,
};

/// The `layoutTransitionAnimation` value the probe's daemon config selects:
/// the one explicit `layoutTransitionAnimation = <bool>` entry, else the
/// documented default (`LayoutConfig::default()`). The Slot Drag commit's
/// expected presentation shape is derived from this, never accepted both ways.
pub(super) fn layout_transition_animation_from_config(
    probe_root: &Path,
) -> Result<bool, ProbeFailure> {
    let path = probe_root.join("config.toml");
    let config = fs::read_to_string(&path).map_err(|error| {
        ProbeFailure::Failed(format!(
            "read Slot Drag daemon config {}: {error}",
            path.display()
        ))
    })?;
    let mut animation = LayoutConfig::default().layout_transition_animation;
    for line in config.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "layoutTransitionAnimation" {
            continue;
        }
        animation = match raw.trim() {
            "true" => true,
            "false" => false,
            other => {
                return Err(ProbeFailure::Failed(format!(
                    "Slot Drag daemon config has an unreadable layoutTransitionAnimation: {other}"
                )));
            }
        };
    }
    Ok(animation)
}

/// Wait until two consecutive daemon tree reads agree on the Window Chain and
/// Slot Profile ratios, so a drag cannot race a pending reconcile or the
/// helper fixture's own scheduled window animation.
pub(super) fn wait_for_stable_chain(
    socket: &Path,
    window_ids: &[WindowId],
) -> Result<String, ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut previous: Option<(Vec<WindowId>, Vec<f64>)> = None;
    let mut last = String::new();
    while Instant::now() < deadline {
        pump_main_loop(Duration::from_millis(200));
        last = send_probe_rpc(
            socket,
            r#"{"id":"slot-drag-tree-stable","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        let snapshot = (tree_window_ids(&last), tree_ratios(&last));
        if snapshot.0.len() == window_ids.len() {
            if previous.as_ref() == Some(&snapshot) {
                return Ok(last);
            }
            previous = Some(snapshot);
        } else {
            previous = None;
        }
    }
    Err(ProbeFailure::Failed(format!(
        "real daemon never settled {} helper windows into one stable Window Chain: tree={last}",
        window_ids.len()
    )))
}

pub(super) fn focused_window_id(socket: &Path) -> Result<WindowId, ProbeFailure> {
    let status = send_probe_rpc(
        socket,
        r#"{"id":"slot-drag-status","method":"status"}"#,
        Duration::from_secs(5),
    )?;
    let value: serde_json::Value = serde_json::from_str(&status)
        .map_err(|error| ProbeFailure::Failed(format!("decode Slot Drag status: {error}")))?;
    value
        .get("data")
        .and_then(|data| data.get("focusedWindowID"))
        .and_then(serde_json::Value::as_str)
        .and_then(|value| value.parse::<u32>().ok())
        .map(WindowId)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "Slot Drag status had no tiled focused WindowID; status={status}"
            ))
        })
}

/// Constraint reads still come from the shared AX/SkyLight snapshot, so a
/// single read can land on a warming or invalidated generation. Twenty pumped
/// turns of 100 ms are the existing probe budget.
const SLOT_LIMIT_ATTEMPTS: usize = 20;
const SLOT_LIMIT_INTERVAL: Duration = Duration::from_millis(100);

/// One Slot of the fixture's Window Chain, as production layout selects it.
#[derive(Debug)]
pub(super) struct SlotObservation {
    pub(super) slot: usize,
    pub(super) window: WindowId,
    pub(super) slot_rect: Rect,
    pub(super) live_frame: Rect,
    pub(super) state: WindowTileState,
}

impl SlotObservation {
    pub(super) fn state_label(&self) -> &'static str {
        self.state.label()
    }

    pub(super) fn is_real(&self) -> bool {
        matches!(self.state, WindowTileState::Normal { .. })
    }
}

/// Reports every Slot's frame and height, plus whether production layout would
/// host a real window or a `SnapshotProxy` there. A degraded Slot parks its
/// real window offscreen, so the Slot Drag Handle would land outside the window
/// the pointer can reach; the probe checks that precondition before the drag
/// instead of reporting it later as an unexplained missing hit test.
pub(super) fn observe_slot_states(
    desktop: &SystemDesktop,
    tree_response: &str,
    chain: &[WindowId],
) -> Result<Vec<SlotObservation>, ProbeFailure> {
    let (_, tree) = container_tree_from_response(tree_response)?;
    let screen = display_for_tree(desktop, &tree)?.visible_frame;
    let layouts = tree.compute_layout(screen);
    let config = LayoutConfig::default();
    let mut slots = Vec::with_capacity(chain.len());
    for (slot, window_id) in chain.iter().enumerate() {
        let Some((node_id, _)) = tree.find_leaf(as_logical(*window_id)) else {
            return Err(ProbeFailure::Failed(format!(
                "Slot Drag tree had no leaf for Window Chain member #{}",
                window_id.0
            )));
        };
        let Some(slot_rect) = layouts.get(&node_id).copied() else {
            return Err(ProbeFailure::Failed(format!(
                "Slot Drag tree computed no Slot rect for #{}; tree={tree_response}",
                window_id.0
            )));
        };
        // The live frame is the WindowServer's answer for this window; the
        // shared AX snapshot can still be a generation behind the daemon's
        // layout and would echo the helper's own pre-tiling frame. A window
        // that exists but will not answer is UNVERIFIED here, never a
        // fabricated degraded Slot.
        let live_frame = live_frame(desktop, *window_id, "Slot Drag Slot")?;
        let state = read_slot_state(desktop, *window_id, live_frame, slot_rect, screen, &config)?;
        slots.push(SlotObservation {
            slot,
            window: *window_id,
            slot_rect,
            live_frame,
            state,
        });
    }
    Ok(slots)
}

/// Production layout selection for one Slot, retried because [`size_limits`]
/// still reads the shared AX snapshot and a single read can fail transiently.
/// Twenty pumped turns of 100 ms are the existing probe budget. A constraint
/// that never becomes readable is missing evidence about this Slot, so the
/// case ends UNVERIFIED instead of reporting a degraded fixture that was never
/// observed.
fn read_slot_state(
    desktop: &SystemDesktop,
    window_id: WindowId,
    live_frame: Rect,
    slot_rect: Rect,
    screen: Rect,
    config: &LayoutConfig,
) -> Result<WindowTileState, ProbeFailure> {
    let mut last_error = None;
    for attempt in 0..SLOT_LIMIT_ATTEMPTS {
        match desktop.size_limits(window_id) {
            Ok(limits) => {
                return Ok(evaluate_window_state_with_frame(
                    limits,
                    Some(live_frame),
                    slot_rect,
                    screen,
                    config,
                ));
            }
            Err(error) => last_error = Some(error),
        }
        if attempt + 1 < SLOT_LIMIT_ATTEMPTS {
            pump_main_loop(SLOT_LIMIT_INTERVAL);
        }
    }
    let reason = last_error.map_or_else(|| "unknown".to_string(), |error| error.to_string());
    probe_log!(
        concat!(
            "real_daemon_slot_drag_slot_limits_unreadable ",
            "window:{} after:{attempts} pumped attempts reason:{reason}"
        ),
        window_id.0,
        attempts = SLOT_LIMIT_ATTEMPTS,
        reason = reason
    );
    Err(ProbeFailure::Unverified(format!(
        "Slot Drag Slot #{} limits stayed unreadable after {SLOT_LIMIT_ATTEMPTS} pumped attempts; \
         last read: {reason}",
        window_id.0
    )))
}

pub(super) fn describe_slots(
    slots: &[SlotObservation],
    focus: WindowId,
    focus_slot: usize,
) -> String {
    let rows = slots
        .iter()
        .map(|slot| {
            let live = format!(
                "{:.1},{:.1} {:.1}x{:.1}",
                slot.live_frame.origin.x,
                slot.live_frame.origin.y,
                slot.live_frame.size.width,
                slot.live_frame.size.height
            );
            format!(
                "slot:{} window:{} height:{:.1} rect:{:.1},{:.1} {:.1}x{:.1} live:{live} state:{}",
                slot.slot,
                slot.window.0,
                slot.slot_rect.size.height,
                slot.slot_rect.origin.x,
                slot.slot_rect.origin.y,
                slot.slot_rect.size.width,
                slot.slot_rect.size.height,
                slot.state_label()
            )
        })
        .collect::<Vec<_>>()
        .join(" | ");
    format!("focus:{} focus_slot:{focus_slot} {rows}", focus.0)
}

/// The Slot Drag Handle is now a layer inside the daemon's Underlay panel, so
/// it has no window size to discover. Rebuild the same inputs the daemon used:
/// the current space tree, the focused tiled WindowID and the owner display's
/// visible frame.
/// Wait until every helper's live WindowServer frame is inside a display and
/// stable across two polls. Layout transitions temporarily park real windows
/// at an off-display anchor; reading the handle before the landing would see
/// that park frame instead of the final Slot rect.
pub(super) fn wait_for_helper_frames_settled(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut previous: Option<Vec<Rect>> = None;
    loop {
        let frames = window_ids
            .iter()
            .map(|window_id| live_frame(desktop, *window_id, "Slot Drag settle"))
            .collect::<Result<Vec<_>, _>>()?;
        let on_display = desktop.displays().is_ok_and(|displays| {
            frames.iter().all(|frame| {
                displays.iter().any(|display| {
                    let bounds = display.frame;
                    frame.origin.x >= bounds.origin.x
                        && frame.origin.y >= bounds.origin.y
                        && frame.origin.x + frame.size.width <= bounds.origin.x + bounds.size.width
                        && frame.origin.y + frame.size.height
                            <= bounds.origin.y + bounds.size.height
                })
            })
        });
        if on_display && previous.as_ref() == Some(&frames) {
            return Ok(());
        }
        previous = on_display.then_some(frames);
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "Slot Drag helper frames did not settle on a display: last={previous:?}"
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

pub(super) fn slot_handle_placement_from_tree(
    desktop: &SystemDesktop,
    tree_response: &str,
    focused: LogicalWindowId,
) -> Result<SlotDragHandlePlacement, ProbeFailure> {
    let (space, tree) = container_tree_from_response(tree_response)?;
    let display = display_for_tree(desktop, &tree)?;
    SlotDragState::handle_placement(
        space,
        &tree,
        slat_platform_api::legacy::FocusOwner::Tiling(focused),
        display.visible_frame,
        InteractionPresentationSpec::default(),
    )
    .ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "Slot Drag tree produced no handle for focused #{}",
            focused.0
        ))
    })
}

pub(super) fn split_handle_placements_from_tree(
    desktop: &SystemDesktop,
    tree_response: &str,
) -> Result<Vec<SplitHandlePlacement>, ProbeFailure> {
    let (_, tree) = container_tree_from_response(tree_response)?;
    let display = display_for_tree(desktop, &tree)?;
    Ok(slat_platform_api::legacy::split_handle_placements(
        &tree,
        display.visible_frame,
    ))
}

fn container_tree_from_response(
    tree_response: &str,
) -> Result<(SpaceId, ContainerTree), ProbeFailure> {
    let value: serde_json::Value = serde_json::from_str(tree_response)
        .map_err(|error| ProbeFailure::Failed(format!("decode Slot Drag tree: {error}")))?;
    let current = value
        .get("data")
        .and_then(|data| data.get("spaces"))
        .and_then(serde_json::Value::as_array)
        .and_then(|spaces| {
            spaces.iter().find(|space| {
                space.get("current").and_then(serde_json::Value::as_bool) == Some(true)
            })
        })
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag tree had no current Space".into()))?;
    let space = current
        .get("spaceId")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| value.parse::<u64>().ok())
        .map(SpaceId)
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag tree had no SpaceId".into()))?;
    let root = current
        .get("tree")
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag current Space had no tree".into()))?;
    let root = parse_container_node(root)?;
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root));
    Ok((space, tree))
}

/// The visible frame the daemon used for this tree: the display holding the
/// first live chain window.
fn display_for_tree(
    desktop: &SystemDesktop,
    tree: &ContainerTree,
) -> Result<slat_platform_api::legacy::DisplayInfo, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("Slot Drag displays: {error}")))?;
    let frame = tree.all_window_ids().into_iter().find_map(|window| {
        desktop
            .live_window(as_surface(window))
            .ok()
            .flatten()
            .and_then(|window| window.frame)
    });
    if let Some(frame) = frame
        && let Some(display) = displays
            .iter()
            .find(|display| display.frame.contains_rect(frame))
    {
        return Ok(display.clone());
    }
    displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .cloned()
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag probe had no display".into()))
}

fn parse_container_node(value: &serde_json::Value) -> Result<ContainerNode, ProbeFailure> {
    let id = value
        .get("containerId")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| value.parse::<ContainerId>().ok())
        .and_then(|id| match id {
            ContainerId::Tiling(node) => Some(node),
            ContainerId::Floating(_) => None,
        })
        .ok_or_else(|| {
            ProbeFailure::Failed("Slot Drag tree node had no tiling ContainerID".into())
        })?;
    match value.get("kind").and_then(serde_json::Value::as_str) {
        Some("leaf") => {
            let window = value
                .get("windowId")
                .and_then(serde_json::Value::as_str)
                .and_then(|value| value.parse::<u64>().ok())
                .map(LogicalWindowId)
                .ok_or_else(|| ProbeFailure::Failed("Slot Drag leaf had no WindowId".into()))?;
            Ok(ContainerNode::leaf(id, window))
        }
        Some("split") => {
            let orientation = match value.get("orientation").and_then(serde_json::Value::as_str) {
                Some("horizontal") => SplitOrientation::Horizontal,
                Some("vertical") => SplitOrientation::Vertical,
                _ => {
                    return Err(ProbeFailure::Failed(
                        "Slot Drag split had no orientation".into(),
                    ));
                }
            };
            let ratios = value
                .get("ratios")
                .and_then(serde_json::Value::as_array)
                .map(|ratios| {
                    ratios
                        .iter()
                        .filter_map(serde_json::Value::as_f64)
                        .collect()
                })
                .unwrap_or_default();
            let children = value
                .get("children")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| ProbeFailure::Failed("Slot Drag split had no children".into()))?
                .iter()
                .map(parse_container_node)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(ContainerNode::split(
                id,
                orientation,
                children,
                Some(ratios),
            ))
        }
        _ => Err(ProbeFailure::Failed(
            "Slot Drag tree node had no kind".into(),
        )),
    }
}
