use crate::legacy::{LogicalWindowId, Rect, SpaceId};
use slat_core::ContainerTree;
use slat_core::{BackdropConfig, BackdropStateConfig};
use slat_platform_api::{BackdropState, BackdropSurface, BackdropSurfaceKey};
use std::collections::{BTreeMap, BTreeSet};

/// Everything one Space knows about backdrop states at one instant.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackdropCandidates {
    pub drag_source: Option<LogicalWindowId>,
    /// Every candidate target; the active one is also listed here.
    pub drag_targets: Vec<LogicalWindowId>,
    pub drag_target_active: Option<LogicalWindowId>,
    /// The parent container rect of the split currently being resized.
    pub split_resize: Option<Rect>,
    pub maximized: Option<LogicalWindowId>,
    /// The live-focused managed tiling window of the current Space. Lower
    /// priority than any drag state, split resize, or maximize.
    pub focused: Option<LogicalWindowId>,
}

/// Highest first, for the states a *window* can carry. A window takes the
/// first state that is both applicable and configured; a window in no gesture
/// produces no surface at all.
///
fn state_config(config: &BackdropConfig, state: BackdropState) -> Option<BackdropStateConfig> {
    match state {
        BackdropState::DragSource => Some(config.drag_source),
        BackdropState::DragTarget => Some(config.drag_target),
        BackdropState::DragTargetActive => Some(config.drag_target_active),
        BackdropState::SplitResize => Some(config.split_resize),
        BackdropState::Maximized => Some(config.maximized),
        BackdropState::Focused => None,
    }
}

fn state_visible(config: &BackdropConfig, state: BackdropState) -> bool {
    if !config.enabled {
        return false;
    }
    match state_config(config, state) {
        Some(colors) => !colors.background.is_none() || !colors.border.is_none(),
        // The resident focus border is not configurable and is visible
        // whenever the backdrop feature is enabled.
        None => true,
    }
}

const WINDOW_STATE_PRIORITY: [BackdropState; 3] = [
    BackdropState::DragTargetActive,
    BackdropState::DragTarget,
    BackdropState::DragSource,
];

pub fn backdrop_surfaces(
    tree: &ContainerTree,
    screen_bounds: Rect,
    maximized_border_rect: Rect,
    presentation: &BackdropConfig,
    candidates: &BackdropCandidates,
) -> Vec<BackdropSurface> {
    let layouts = tree.compute_container_layout(screen_bounds);
    let window_radius = tree.config.window_corner_radius + tree.config.container_padding;

    let split_rect = candidates
        .split_resize
        .filter(|_| state_visible(presentation, BackdropState::SplitResize));

    // While maximizing, the target leaves only the ring uncovered and every
    // other window is parked, so a band elsewhere describes geometry the
    // screen no longer shows. The resize gesture outranks the mode; it cannot
    // co-occur in practice because entering Maximize cancels pointer gestures.
    if candidates.maximized.is_some() {
        if let Some(rect) = split_rect {
            return vec![BackdropSurface {
                key: BackdropSurfaceKey::SplitResize,
                state: BackdropState::SplitResize,
                rect,
                corner_radius: window_radius,
            }];
        }
        if !state_visible(presentation, BackdropState::Maximized) {
            return Vec::new();
        }
        return vec![BackdropSurface {
            key: BackdropSurfaceKey::Focused,
            state: BackdropState::Maximized,
            rect: maximized_border_rect,
            corner_radius: tree.config.window_corner_radius,
        }];
    }

    let mut states_by_window: BTreeMap<LogicalWindowId, Vec<BackdropState>> = BTreeMap::new();
    if let Some(window) = candidates.drag_source {
        states_by_window
            .entry(window)
            .or_default()
            .push(BackdropState::DragSource);
    }
    for window in &candidates.drag_targets {
        states_by_window
            .entry(*window)
            .or_default()
            .push(BackdropState::DragTarget);
    }
    if let Some(window) = candidates.drag_target_active {
        states_by_window
            .entry(window)
            .or_default()
            .push(BackdropState::DragTargetActive);
    }

    let mut surfaces = Vec::with_capacity(states_by_window.len() + 1);
    for (window, states) in states_by_window {
        let Some((node_id, _)) = tree.find_leaf(window) else {
            continue;
        };
        let Some(container) = layouts.get(&node_id).copied() else {
            continue;
        };
        // The resize region owns its padding band; a second surface inside it
        // would stack two colours on the same band.
        if split_rect.is_some_and(|split| split.contains_rect(container)) {
            continue;
        }
        let Some(state) = WINDOW_STATE_PRIORITY
            .into_iter()
            .find(|state| states.contains(state) && state_visible(presentation, *state))
        else {
            continue;
        };
        surfaces.push(BackdropSurface {
            key: BackdropSurfaceKey::Window(window),
            state,
            rect: container,
            corner_radius: window_radius,
        });
    }

    if let Some(rect) = split_rect {
        surfaces.push(BackdropSurface {
            key: BackdropSurfaceKey::SplitResize,
            state: BackdropState::SplitResize,
            rect,
            corner_radius: window_radius,
        });
    }

    // The resident focus border yields to every active drag state and to any
    // resize region; it only paints for a live-focused managed tiling window.
    if !surfaces.iter().any(|surface| surface.state.is_drag())
        && let Some(window) = candidates.focused
        && state_visible(presentation, BackdropState::Focused)
        && let Some((node_id, _)) = tree.find_leaf(window)
        && let Some(container) = layouts.get(&node_id).copied()
        && !split_rect.is_some_and(|split| split.contains_rect(container))
        && !surfaces
            .iter()
            .any(|surface| surface.key == BackdropSurfaceKey::Window(window))
    {
        surfaces.push(BackdropSurface {
            key: BackdropSurfaceKey::Focused,
            state: BackdropState::Focused,
            rect: container,
            corner_radius: window_radius,
        });
    }

    surfaces
}

/// One presentation pass split between the two resident presenters.
///
/// The composition root owns both: `band` draws below real windows, `overlay`
/// draws above them. A surface may appear in both lists when the state paints a
/// BelowNormal band and a Floating outline (a configured drag state).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackdropRouting {
    pub band: Vec<BackdropSurface>,
    pub overlay: Vec<BackdropSurface>,
}

/// Route every surface to the layers that own its paint. The daemon call site
/// stays a single `present()`: this is the only place that decides which
/// presenter sees a surface.
pub fn route_backdrop_surfaces(
    presentation: &BackdropConfig,
    surfaces: &[BackdropSurface],
) -> BackdropRouting {
    route_backdrop_surfaces_with(
        surfaces,
        |state| !state.is_drag() && state_visible(presentation, state),
        |state| state.is_drag() && state_visible(presentation, state),
    )
}

/// Shared routing loop: `band_paints` and `overlay_paints` answer whether a
/// state has a visible paint for that presenter. Callers with their own
/// resolved style (the macOS presentation spec) pass predicates instead of a
/// `BackdropConfig`, so band/overlay routing lives in exactly one place.
pub fn route_backdrop_surfaces_with(
    surfaces: &[BackdropSurface],
    band_paints: impl Fn(BackdropState) -> bool,
    overlay_paints: impl Fn(BackdropState) -> bool,
) -> BackdropRouting {
    let mut routing = BackdropRouting::default();
    for surface in surfaces {
        if band_paints(surface.state) {
            routing.band.push(*surface);
        }
        if overlay_paints(surface.state) {
            routing.overlay.push(*surface);
        }
    }
    routing
}

pub trait BackdropPresenting {
    /// `None` hides every retained surface: global pause, Stage Manager, or
    /// shutdown. `Some(space)` replaces only that Space's surfaces; other
    /// Spaces keep their windows, because macOS owns Space visibility
    /// (ADR-0028).
    fn present(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]);

    /// Retire windows whose Space is no longer Known. An empty set retires all.
    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>);

    /// Advance implementation-owned time state with the single tick's clock.
    fn advance(&mut self, _now: std::time::Instant) {}

    /// Earliest instant this presenter needs the next tick.
    fn next_deadline(&self, _frame: std::time::Duration) -> Option<std::time::Instant> {
        None
    }
}

/// The window each surface belongs to, for the daemon's coverage filter.
pub fn surface_window(surface: &BackdropSurface) -> Option<LogicalWindowId> {
    match surface.key {
        BackdropSurfaceKey::Window(window) => Some(window),
        BackdropSurfaceKey::SplitResize | BackdropSurfaceKey::Focused => None,
    }
}
