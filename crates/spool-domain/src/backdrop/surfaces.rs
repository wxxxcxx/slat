use crate::{
    BackdropPresentationSpec, BackdropState, ContainerTree, LogicalWindowId, Rect, SpaceId,
};
use std::collections::{BTreeMap, BTreeSet};

/// Stable identity of a surface. `NodeId` is rebuilt every layout pass, so it
/// must never key a platform window; `LogicalWindowId` and the single resize gesture
/// are the only identities that survive a retile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BackdropSurfaceKey {
    Window(LogicalWindowId),
    SplitResize,
    /// Space-level singleton for the resident focus frame — shared by both
    /// `BackdropState::Focused` and `BackdropState::Maximized` so focus moves
    /// and maximize enter/exit reuse the same layer and animate smoothly.
    Focused,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropSurface {
    pub key: BackdropSurfaceKey,
    pub state: BackdropState,
    /// Container rect for band states. For `maximized` it is the applied
    /// window frame expanded by the ring (the visible frame): the window
    /// covers the inner area while the border stays visible in the ring
    /// (ADR-0038 §6).
    pub rect: Rect,
    pub corner_radius: f64,
}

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
/// `SplitResize`, `Maximized` and `Focused` are singleton modes rather than
/// per-window states: the resize region, the maximized ring and the resident
/// focus border own their rectangles, so the function resolves them before
/// consulting this table. The overall ordering is `dragTargetActive >
/// dragTarget > dragSource > splitResize > maximized > focused`.
const WINDOW_STATE_PRIORITY: [BackdropState; 3] = [
    BackdropState::DragTargetActive,
    BackdropState::DragTarget,
    BackdropState::DragSource,
];

pub fn backdrop_surfaces(
    tree: &ContainerTree,
    screen_bounds: Rect,
    maximized_border_rect: Rect,
    presentation: &BackdropPresentationSpec,
    candidates: &BackdropCandidates,
) -> Vec<BackdropSurface> {
    let layouts = tree.compute_container_layout(screen_bounds);
    let window_radius = tree.config.window_corner_radius + tree.config.container_padding;

    let split_rect = candidates
        .split_resize
        .filter(|_| presentation.style(BackdropState::SplitResize).is_visible());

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
        if !presentation.style(BackdropState::Maximized).is_visible() {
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
            .find(|state| states.contains(state) && presentation.style(*state).is_visible())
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
        && presentation.style(BackdropState::Focused).is_visible()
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
    presentation: &BackdropPresentationSpec,
    surfaces: &[BackdropSurface],
) -> BackdropRouting {
    let mut routing = BackdropRouting::default();
    for surface in surfaces {
        if presentation.band_style(surface.state).is_some() {
            routing.band.push(*surface);
        }
        if presentation.overlay_paint(surface.state).is_some() {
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
}

/// The window each surface belongs to, for the daemon's coverage filter.
pub fn surface_window(surface: &BackdropSurface) -> Option<LogicalWindowId> {
    match surface.key {
        BackdropSurfaceKey::Window(window) => Some(window),
        BackdropSurfaceKey::SplitResize | BackdropSurfaceKey::Focused => None,
    }
}
