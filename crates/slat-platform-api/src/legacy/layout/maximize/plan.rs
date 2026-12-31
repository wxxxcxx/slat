//! Pure Maximize exit planning: resolves one [`MaximizeExitPlacement`] per
//! window from engine truth alone (Window Chain geometry + Layout Memory
//! constraints), without reading live Accessibility facts for tiled slots.

use super::super::containment::{WindowTileState, evaluate_window_state_with_frame};
use super::super::reconcile::LayoutMemory;
use super::exit_placements::MaximizeExitPlacement;
use crate::legacy::{
    ContainerTree, LogicalWindowId, MaximizeExit, MaximizeLayer, Rect, WindowLimits,
};

/// Engine truth inputs for [`plan_maximize_exit_placements`].
pub struct MaximizeExitPlanInput<'a> {
    pub exit: &'a MaximizeExit,
    pub screen_bounds: Rect,
    pub tree: Option<&'a ContainerTree>,
    pub memory: Option<&'a LayoutMemory>,
    pub target_in_space: bool,
    pub chain_ids: &'a [LogicalWindowId],
}

/// Resolve a Maximize exit into one presentation per window from engine truth
/// alone: the Window Chain geometry plus the constraints Layout Memory already
/// recorded.
///
/// The two closures keep platform/space membership queries outside this pure
/// planner:
/// - `is_floating(id)` reports whether a non-chain parked window belongs to
///   the Floating Layer;
/// - `skip_passed_through(id)` reports whether a non-chain parked window reads
///   as passed-through (sheet/dialog/panel) and is NOT currently parked
///   offscreen by Layout Memory.
pub fn plan_maximize_exit_placements(
    input: &MaximizeExitPlanInput<'_>,
    is_floating: impl Fn(LogicalWindowId) -> bool,
    skip_passed_through: impl Fn(LogicalWindowId) -> bool,
) -> Vec<MaximizeExitPlacement> {
    let MaximizeExitPlanInput {
        exit,
        screen_bounds,
        tree,
        memory,
        target_in_space,
        chain_ids,
    } = *input;
    let layouts = tree.map(|tree| tree.compute_layout(screen_bounds));
    let config = tree.map(|tree| tree.config.clone()).unwrap_or_default();

    // Evaluate a tiled window against its slot with the constraints known
    // before Maximize began. Unknown constraints stay unconstrained: exit must
    // not invent a proxy from a frame it has not read.
    let tiled_state = |window_id: LogicalWindowId| -> Option<WindowTileState> {
        let tree = tree?;
        let layouts = layouts.as_ref()?;
        let (node_id, _) = tree.find_leaf(window_id)?;
        let container = layouts.get(&node_id).copied()?;
        let limits = memory
            .and_then(|memory| memory.known_limits(window_id))
            .unwrap_or_else(WindowLimits::unconstrained);
        Some(evaluate_window_state_with_frame(
            limits,
            None,
            container,
            screen_bounds,
            &config,
        ))
    };
    let resolve_tiled =
        |window_id: LogicalWindowId, recorded: Option<WindowTileState>, fallback: Rect| {
            // Known constraints decide the presentation outright. Only an
            // unknown constraint set falls back to the recorded proxy: it must
            // not expose a window that was parked because it did not fit, when
            // the exit cannot prove that it now does.
            let constraints_known = memory
                .and_then(|memory| memory.known_limits(window_id))
                .is_some_and(|limits| {
                    limits.min_width_known
                        && limits.min_height_known
                        && limits.max_width_known
                        && limits.max_height_known
                });
            let recorded_proxy =
                recorded.filter(|state| matches!(state, WindowTileState::SnapshotProxy { .. }));
            match tiled_state(window_id) {
                Some(state) if constraints_known => state,
                Some(state) => recorded_proxy.unwrap_or(state),
                None => recorded_proxy.unwrap_or(WindowTileState::Normal { frame: fallback }),
            }
        };

    let target_state = match exit.layer {
        MaximizeLayer::Tiling => resolve_tiled(
            exit.target,
            exit.target_return_state.clone(),
            exit.target_return_frame,
        ),
        MaximizeLayer::Floating => {
            exit.target_return_state
                .clone()
                .unwrap_or(WindowTileState::Normal {
                    frame: exit.target_return_frame,
                })
        }
    };

    let mut placements = Vec::new();
    if target_in_space {
        placements.push(MaximizeExitPlacement {
            window_id: exit.target,
            state: target_state,
        });
    }
    // Restore tiled windows in their original Window Chain order, then any
    // parked Floating Layer windows. A Window Chain window that joined while
    // Maximize was active has no parked entry yet and is restored from its
    // fresh chain container.
    for window_id in chain_ids {
        if *window_id == exit.target {
            continue;
        }
        let recorded = exit.parked_return_states.get(window_id).cloned();
        let state = if let Some(frame) = exit.parked_return_frames.get(window_id) {
            resolve_tiled(*window_id, recorded, *frame)
        } else {
            match tiled_state(*window_id) {
                Some(state) => state,
                None => continue,
            }
        };
        placements.push(MaximizeExitPlacement {
            window_id: *window_id,
            state,
        });
    }
    for (window_id, frame) in &exit.parked_return_frames {
        if *window_id == exit.target || chain_ids.contains(window_id) {
            continue;
        }
        if skip_passed_through(*window_id) {
            continue;
        }
        let recorded = exit.parked_return_states.get(window_id).cloned();
        let state = if is_floating(*window_id) {
            // A Floating Layer window never runs the tiled pass, so the only
            // state Layout Memory can hold for it is the Maximize write
            // itself. Its restore frame is the one the record kept.
            WindowTileState::Normal { frame: *frame }
        } else {
            resolve_tiled(*window_id, recorded, *frame)
        };
        placements.push(MaximizeExitPlacement {
            window_id: *window_id,
            state,
        });
    }
    placements
}
