//! Backdrop state resolution.
//!
//! The backdrop is a status indicator, not a per-window decoration: a surface
//! exists only while its window carries a state. This module turns the engine
//! facts the daemon already owns (focus owner, Slot Drag, Split Handle drag,
//! maximize) into at most one surface per window plus one split-resize region.

use crate::{BackdropPresentationSpec, BackdropState, ContainerTree, Rect, SpaceId, WindowId};
use std::collections::{BTreeMap, BTreeSet};

/// Stable identity of a surface. `NodeId` is rebuilt every layout pass, so it
/// must never key a platform window; `WindowId` and the single resize gesture
/// are the only identities that survive a retile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BackdropSurfaceKey {
    Window(WindowId),
    SplitResize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropSurface {
    pub key: BackdropSurfaceKey,
    pub state: BackdropState,
    /// Container rect for band states, the applied window frame for `maximized`.
    pub rect: Rect,
    pub corner_radius: f64,
}

/// Everything one Space knows about backdrop states at one instant.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackdropCandidates {
    /// The focused tiled window. Floating focus never produces a band.
    pub focus: Option<WindowId>,
    pub drag_source: Option<WindowId>,
    /// Every candidate target; the active one is also listed here.
    pub drag_targets: Vec<WindowId>,
    pub drag_target_active: Option<WindowId>,
    /// The parent container rect of the split currently being resized.
    pub split_resize: Option<Rect>,
    pub maximized: Option<WindowId>,
}

/// Highest first. A window takes the first state that is both applicable and
/// configured; `focus` is the ambient fallback.
const WINDOW_STATE_PRIORITY: [BackdropState; 5] = [
    BackdropState::DragTargetActive,
    BackdropState::DragTarget,
    BackdropState::DragSource,
    BackdropState::Maximized,
    BackdropState::Focus,
];

pub fn backdrop_surfaces(
    tree: &ContainerTree,
    screen_bounds: Rect,
    maximized_frame: Rect,
    presentation: &BackdropPresentationSpec,
    candidates: &BackdropCandidates,
) -> Vec<BackdropSurface> {
    let layouts = tree.compute_container_layout(screen_bounds);
    let window_radius = tree.config.window_corner_radius + tree.config.container_padding;

    let split_rect = candidates
        .split_resize
        .filter(|_| presentation.style(BackdropState::SplitResize).is_visible());

    // While maximizing, the target covers the whole visible frame and every
    // other window is parked, so a band elsewhere describes geometry the
    // screen no longer shows. The resize gesture outranks the mode; it cannot
    // co-occur in practice because entering Maximize cancels pointer gestures.
    if let Some(window) = candidates.maximized {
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
            key: BackdropSurfaceKey::Window(window),
            state: BackdropState::Maximized,
            rect: maximized_frame,
            corner_radius: tree.config.window_corner_radius,
        }];
    }

    let mut states_by_window: BTreeMap<WindowId, Vec<BackdropState>> = BTreeMap::new();
    if let Some(window) = candidates.focus {
        states_by_window
            .entry(window)
            .or_default()
            .push(BackdropState::Focus);
    }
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
        if split_rect.is_some_and(|split| contains_rect(split, container)) {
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

    surfaces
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
pub fn surface_window(surface: &BackdropSurface) -> Option<WindowId> {
    match surface.key {
        BackdropSurfaceKey::Window(window) => Some(window),
        BackdropSurfaceKey::SplitResize => None,
    }
}

fn contains_rect(outer: Rect, inner: Rect) -> bool {
    let epsilon = 0.5;
    inner.origin.x >= outer.origin.x - epsilon
        && inner.origin.y >= outer.origin.y - epsilon
        && inner.origin.x + inner.size.width <= outer.origin.x + outer.size.width + epsilon
        && inner.origin.y + inner.size.height <= outer.origin.y + outer.size.height + epsilon
}

#[cfg(test)]
mod tests {
    use super::{BackdropCandidates, BackdropSurfaceKey, backdrop_surfaces, surface_window};
    use crate::{
        BackdropColor, BackdropPresentationSpec, BackdropState, ContainerNode, ContainerTree,
        LayoutConfig, LayoutPadding, NodeId, Rect, SplitOrientation, WindowId,
    };

    fn tree() -> ContainerTree {
        let root = ContainerNode::split(
            NodeId(3),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(NodeId(1), WindowId(1)),
                ContainerNode::leaf(NodeId(2), WindowId(2)),
            ],
            None,
        );
        let mut tree = ContainerTree::new(LayoutConfig {
            space_padding: LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            ..LayoutConfig::default()
        });
        tree.set_root(Some(root));
        tree
    }

    fn screen() -> Rect {
        Rect::new(0.0, 0.0, 1000.0, 800.0)
    }

    fn drag_presentation() -> BackdropPresentationSpec {
        let mut presentation = BackdropPresentationSpec::default();
        for state in [
            BackdropState::DragSource,
            BackdropState::DragTarget,
            BackdropState::DragTargetActive,
        ] {
            match state {
                BackdropState::DragSource => {
                    presentation.drag_source.background = BackdropColor::Rgba(1, 2, 3, 255);
                }
                BackdropState::DragTarget => {
                    presentation.drag_target.background = BackdropColor::Rgba(4, 5, 6, 255);
                }
                _ => {
                    presentation.drag_target_active.background = BackdropColor::Rgba(7, 8, 9, 255);
                }
            }
        }
        presentation
    }

    fn focus(window: u32) -> BackdropCandidates {
        BackdropCandidates {
            focus: Some(WindowId(window)),
            ..BackdropCandidates::default()
        }
    }

    #[test]
    fn focus_fills_the_container_rect_and_ignores_floating_owners() {
        let tree = tree();
        let surfaces = backdrop_surfaces(
            &tree,
            screen(),
            screen(),
            &BackdropPresentationSpec::default(),
            &focus(1),
        );
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].key, BackdropSurfaceKey::Window(WindowId(1)));
        assert_eq!(surfaces[0].state, BackdropState::Focus);
        assert_eq!(surfaces[0].rect, Rect::new(0.0, 0.0, 500.0, 800.0));
        assert_eq!(surfaces[0].corner_radius, 16.0);
        assert_eq!(surface_window(&surfaces[0]), Some(WindowId(1)));

        assert!(
            backdrop_surfaces(
                &tree,
                screen(),
                screen(),
                &BackdropPresentationSpec::default(),
                &BackdropCandidates::default(),
            )
            .is_empty()
        );
    }

    #[test]
    fn one_window_carries_one_surface_and_the_strongest_state_wins() {
        let tree = tree();
        let default = drag_presentation();
        let cases = [
            (
                BackdropCandidates {
                    drag_source: Some(WindowId(1)),
                    ..focus(1)
                },
                BackdropState::DragSource,
            ),
            (
                BackdropCandidates {
                    drag_source: Some(WindowId(1)),
                    drag_targets: vec![WindowId(1)],
                    ..focus(1)
                },
                BackdropState::DragTarget,
            ),
            (
                BackdropCandidates {
                    drag_source: Some(WindowId(1)),
                    drag_targets: vec![WindowId(1)],
                    drag_target_active: Some(WindowId(1)),
                    ..focus(1)
                },
                BackdropState::DragTargetActive,
            ),
        ];
        for (candidates, expected) in cases {
            let surfaces = backdrop_surfaces(&tree, screen(), screen(), &default, &candidates);
            assert_eq!(surfaces.len(), 1, "{expected:?}");
            assert_eq!(surfaces[0].key, BackdropSurfaceKey::Window(WindowId(1)));
            assert_eq!(surfaces[0].state, expected);
        }
    }

    #[test]
    fn a_disabled_state_falls_through_to_the_next_applicable_one() {
        let tree = tree();
        let mut presentation = BackdropPresentationSpec::default();
        presentation.drag_source.background = BackdropColor::None;
        presentation.drag_source.border = BackdropColor::None;
        let candidates = BackdropCandidates {
            drag_source: Some(WindowId(1)),
            ..focus(1)
        };
        let surfaces = backdrop_surfaces(&tree, screen(), screen(), &presentation, &candidates);
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].state, BackdropState::Focus);
    }

    #[test]
    fn split_resize_owns_one_region_and_suppresses_bands_inside_it() {
        let tree = tree();
        let candidates = BackdropCandidates {
            split_resize: Some(Rect::new(0.0, 0.0, 500.0, 800.0)),
            ..focus(1)
        };
        let surfaces = backdrop_surfaces(
            &tree,
            screen(),
            screen(),
            &BackdropPresentationSpec::default(),
            &candidates,
        );
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].key, BackdropSurfaceKey::SplitResize);
        assert_eq!(surfaces[0].state, BackdropState::SplitResize);
        assert_eq!(surfaces[0].rect, Rect::new(0.0, 0.0, 500.0, 800.0));

        // A window outside the resized region keeps its own surface.
        let candidates = BackdropCandidates {
            split_resize: Some(Rect::new(0.0, 0.0, 500.0, 800.0)),
            ..focus(2)
        };
        let surfaces = backdrop_surfaces(
            &tree,
            screen(),
            screen(),
            &BackdropPresentationSpec::default(),
            &candidates,
        );
        assert_eq!(surfaces.len(), 2);
    }

    #[test]
    fn split_resize_outranks_the_maximize_mode() {
        let tree = tree();
        let candidates = BackdropCandidates {
            split_resize: Some(Rect::new(100.0, 100.0, 300.0, 300.0)),
            maximized: Some(WindowId(1)),
            ..BackdropCandidates::default()
        };
        let surfaces = backdrop_surfaces(
            &tree,
            screen(),
            screen(),
            &BackdropPresentationSpec::default(),
            &candidates,
        );
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].state, BackdropState::SplitResize);
        assert_eq!(surfaces[0].rect, Rect::new(100.0, 100.0, 300.0, 300.0));
    }

    #[test]
    fn maximizing_returns_only_the_applied_frame_and_nothing_when_disabled() {
        let tree = tree();
        let candidates = BackdropCandidates {
            maximized: Some(WindowId(1)),
            ..focus(2)
        };
        let surfaces = backdrop_surfaces(
            &tree,
            screen(),
            Rect::new(0.0, 25.0, 1000.0, 775.0),
            &BackdropPresentationSpec::default(),
            &candidates,
        );
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].key, BackdropSurfaceKey::Window(WindowId(1)));
        assert_eq!(surfaces[0].state, BackdropState::Maximized);
        assert_eq!(surfaces[0].rect, Rect::new(0.0, 25.0, 1000.0, 775.0));
        assert_eq!(surfaces[0].corner_radius, 10.0);

        let mut presentation = BackdropPresentationSpec::default();
        presentation.maximized.border = BackdropColor::None;
        assert!(
            backdrop_surfaces(&tree, screen(), screen(), &presentation, &candidates).is_empty()
        );
    }

    #[test]
    fn targets_outside_the_tiling_tree_never_produce_a_surface() {
        let tree = tree();
        let candidates = BackdropCandidates {
            drag_targets: vec![WindowId(99)],
            drag_target_active: Some(WindowId(99)),
            ..focus(1)
        };
        let surfaces = backdrop_surfaces(
            &tree,
            screen(),
            screen(),
            &BackdropPresentationSpec::default(),
            &candidates,
        );
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].key, BackdropSurfaceKey::Window(WindowId(1)));
        assert_eq!(surfaces[0].state, BackdropState::Focus);
    }

    #[test]
    fn disabled_feature_and_unknown_windows_produce_no_surface() {
        let tree = tree();
        let presentation = BackdropPresentationSpec::from_config(&crate::BackdropConfig {
            enabled: false,
            ..crate::BackdropConfig::default()
        });
        assert!(backdrop_surfaces(&tree, screen(), screen(), &presentation, &focus(1)).is_empty());
        assert!(
            backdrop_surfaces(
                &tree,
                screen(),
                screen(),
                &BackdropPresentationSpec::default(),
                &focus(99)
            )
            .is_empty()
        );
    }
}
