use super::{
    BackdropCandidates, BackdropSurface, BackdropSurfaceKey, backdrop_surfaces,
    route_backdrop_surfaces, surface_window,
};
use crate::legacy::{
    BackdropColor, BackdropPresentationSpec, BackdropState, BackdropStateStyle, ContainerNode,
    ContainerTree, LayoutConfig, LayoutPadding, LogicalWindowId, NodeId, PresentationColor, Rect,
    SplitOrientation,
};

fn tree() -> ContainerTree {
    let root = ContainerNode::split(
        NodeId(3),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(1), LogicalWindowId(1)),
            ContainerNode::leaf(NodeId(2), LogicalWindowId(2)),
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

fn drag_source(window: u64) -> BackdropCandidates {
    BackdropCandidates {
        drag_source: Some(LogicalWindowId(window)),
        ..BackdropCandidates::default()
    }
}

#[test]
fn a_space_at_rest_paints_nothing_and_a_drag_source_fills_its_container_rect() {
    let tree = tree();
    // The candidate set carries no focus input at all, so a quiet Space — even
    // one with a focused window — produces no surface.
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

    let surfaces = backdrop_surfaces(
        &tree,
        screen(),
        screen(),
        &BackdropPresentationSpec::default(),
        &drag_source(1),
    );
    assert_eq!(surfaces.len(), 1);
    assert_eq!(
        surfaces[0].key,
        BackdropSurfaceKey::Window(LogicalWindowId(1))
    );
    assert_eq!(surfaces[0].state, BackdropState::DragSource);
    assert_eq!(surfaces[0].rect, Rect::new(0.0, 0.0, 500.0, 800.0));
    assert_eq!(surfaces[0].corner_radius, 16.0);
    assert_eq!(surface_window(&surfaces[0]), Some(LogicalWindowId(1)));
}

#[test]
fn one_window_carries_one_surface_and_the_strongest_state_wins() {
    let tree = tree();
    let default = drag_presentation();
    let cases = [
        (
            BackdropCandidates {
                drag_source: Some(LogicalWindowId(1)),
                ..drag_source(1)
            },
            BackdropState::DragSource,
        ),
        (
            BackdropCandidates {
                drag_source: Some(LogicalWindowId(1)),
                drag_targets: vec![LogicalWindowId(1)],
                ..drag_source(1)
            },
            BackdropState::DragTarget,
        ),
        (
            BackdropCandidates {
                drag_source: Some(LogicalWindowId(1)),
                drag_targets: vec![LogicalWindowId(1)],
                drag_target_active: Some(LogicalWindowId(1)),
                ..drag_source(1)
            },
            BackdropState::DragTargetActive,
        ),
    ];
    for (candidates, expected) in cases {
        let surfaces = backdrop_surfaces(&tree, screen(), screen(), &default, &candidates);
        assert_eq!(surfaces.len(), 1, "{expected:?}");
        assert_eq!(
            surfaces[0].key,
            BackdropSurfaceKey::Window(LogicalWindowId(1))
        );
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
        drag_source: Some(LogicalWindowId(1)),
        drag_targets: vec![LogicalWindowId(1)],
        ..BackdropCandidates::default()
    };
    // The fallback order is `dragTargetActive > dragTarget > dragSource`. An
    // unhovered `DragTarget` paints nothing by default (scheme A,
    // `window-drag-redesign` §2.3), so with the source disabled the window has
    // nothing to show until it is the hovered target.
    assert!(
        backdrop_surfaces(&tree, screen(), screen(), &presentation, &candidates).is_empty(),
        "an unhovered candidate with a disabled source has nothing to paint"
    );
    let hovered = BackdropCandidates {
        drag_target_active: Some(LogicalWindowId(1)),
        ..candidates.clone()
    };
    let surfaces = backdrop_surfaces(&tree, screen(), screen(), &presentation, &hovered);
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].state, BackdropState::DragTargetActive);

    // With every applicable state disabled the window drops out entirely:
    // there is no ambient state left to fall back to.
    presentation.drag_target_active.border = BackdropColor::None;
    presentation.drag_target_active.background = BackdropColor::None;
    presentation.drag_target.border = BackdropColor::None;
    assert!(
        backdrop_surfaces(&tree, screen(), screen(), &presentation, &hovered).is_empty(),
        "a disabled active target with a disabled source leaves no surface"
    );
}

#[test]
fn split_resize_owns_one_region_and_suppresses_bands_inside_it() {
    let tree = tree();
    // A configured (opt-in) resize band owns its region; the default style
    // is invisible, so a Split Handle press alone never gets here.
    let presentation = BackdropPresentationSpec {
        split_resize: BackdropStateStyle {
            background: BackdropColor::Semantic(PresentationColor::Accent),
            ..BackdropPresentationSpec::default().split_resize
        },
        ..BackdropPresentationSpec::default()
    };
    let candidates = BackdropCandidates {
        split_resize: Some(Rect::new(0.0, 0.0, 500.0, 800.0)),
        ..drag_source(1)
    };
    let surfaces = backdrop_surfaces(&tree, screen(), screen(), &presentation, &candidates);
    // The resize region owns its padding band; the drag source inside it is
    // suppressed rather than stacked on the same rectangle.
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].key, BackdropSurfaceKey::SplitResize);
    assert_eq!(surfaces[0].state, BackdropState::SplitResize);
    assert_eq!(surfaces[0].rect, Rect::new(0.0, 0.0, 500.0, 800.0));

    // A window outside the resized region keeps its own surface.
    let candidates = BackdropCandidates {
        split_resize: Some(Rect::new(0.0, 0.0, 500.0, 800.0)),
        ..drag_source(2)
    };
    let surfaces = backdrop_surfaces(&tree, screen(), screen(), &presentation, &candidates);
    assert_eq!(surfaces.len(), 2);
}

/// The default `splitResize` style is invisible, so a candidate rect alone
/// produces no surface: the press never outlines the split's parent rect.
#[test]
fn an_invisible_split_resize_style_paints_no_resize_surface() {
    let candidates = BackdropCandidates {
        split_resize: Some(Rect::new(0.0, 0.0, 500.0, 800.0)),
        ..drag_source(1)
    };
    let surfaces = backdrop_surfaces(
        &tree(),
        screen(),
        screen(),
        &BackdropPresentationSpec::default(),
        &candidates,
    );
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].state, BackdropState::DragSource);
}

#[test]
fn split_resize_outranks_the_maximize_mode() {
    let tree = tree();
    let presentation = BackdropPresentationSpec {
        split_resize: BackdropStateStyle {
            border: BackdropColor::Semantic(PresentationColor::Accent),
            ..BackdropPresentationSpec::default().split_resize
        },
        ..BackdropPresentationSpec::default()
    };
    let candidates = BackdropCandidates {
        split_resize: Some(Rect::new(100.0, 100.0, 300.0, 300.0)),
        maximized: Some(LogicalWindowId(1)),
        ..BackdropCandidates::default()
    };
    let surfaces = backdrop_surfaces(&tree, screen(), screen(), &presentation, &candidates);
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].state, BackdropState::SplitResize);
    assert_eq!(surfaces[0].rect, Rect::new(100.0, 100.0, 300.0, 300.0));
}

#[test]
fn maximizing_returns_only_the_applied_frame_and_nothing_when_disabled() {
    let tree = tree();
    let candidates = BackdropCandidates {
        maximized: Some(LogicalWindowId(1)),
        ..drag_source(2)
    };
    let surfaces = backdrop_surfaces(
        &tree,
        screen(),
        Rect::new(0.0, 25.0, 1000.0, 775.0),
        &BackdropPresentationSpec::default(),
        &candidates,
    );
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].key, BackdropSurfaceKey::Focused);
    assert_eq!(surfaces[0].state, BackdropState::Maximized);
    assert_eq!(surfaces[0].rect, Rect::new(0.0, 25.0, 1000.0, 775.0));
    assert_eq!(surfaces[0].corner_radius, 10.0);

    let mut presentation = BackdropPresentationSpec::default();
    presentation.maximized.border = BackdropColor::None;
    assert!(backdrop_surfaces(&tree, screen(), screen(), &presentation, &candidates).is_empty());
}

#[test]
fn the_maximized_border_rect_encloses_the_ring_inset_window_frame() {
    let tree = tree();
    let visible = Rect::new(-1920.0, 25.0, 1000.0, 750.0);
    let padding = LayoutPadding {
        top: 4.0,
        bottom: 10.0,
        left: 2.0,
        right: 8.0,
    };
    let container_padding = 6.0;
    let window = crate::legacy::maximize_target_rect(visible, padding, container_padding);
    let border_rect = crate::legacy::maximized_border_rect(
        visible,
        padding,
        container_padding,
        crate::legacy::BACKDROP_MAXIMIZED_BORDER_WIDTH,
    );
    let candidates = BackdropCandidates {
        maximized: Some(LogicalWindowId(1)),
        ..BackdropCandidates::default()
    };
    let surfaces = backdrop_surfaces(
        &tree,
        visible,
        border_rect,
        &BackdropPresentationSpec::default(),
        &candidates,
    );
    assert_eq!(surfaces.len(), 1);
    let border = &surfaces[0];
    assert_eq!(border.state, BackdropState::Maximized);
    assert_eq!(
        border.rect, border_rect,
        "the border layer hugs the maximized target inside the padding ring"
    );
    assert!(visible.contains_rect(border.rect));
    assert!(
        border.rect.contains_rect(window),
        "the border layer must contain the window frame"
    );
    assert!(
        border.rect.size.width > window.size.width && border.rect.size.height > window.size.height,
        "the window frame must not fully cover its border layer: \
         border={:?} window={window:?}",
        border.rect
    );
    assert_eq!(
        window.origin.x,
        visible.origin.x + padding.left + container_padding
    );
    assert_eq!(
        window.origin.y,
        visible.origin.y + padding.top + container_padding
    );
}

#[test]
fn targets_outside_the_tiling_tree_never_produce_a_surface() {
    let tree = tree();
    let candidates = BackdropCandidates {
        drag_targets: vec![LogicalWindowId(99)],
        drag_target_active: Some(LogicalWindowId(99)),
        ..drag_source(98)
    };
    let surfaces = backdrop_surfaces(
        &tree,
        screen(),
        screen(),
        &BackdropPresentationSpec::default(),
        &candidates,
    );
    // Every candidate sits outside the tiling tree: nothing is drawn. The
    // focused window is not a candidate any more, so it cannot stand in for a
    // missing target.
    assert!(surfaces.is_empty());
}

#[test]
fn routing_sends_every_resident_state_to_the_band_and_none_to_the_overlay() {
    // An opted-in resize band: the default style is invisible (split-handle-
    // polish ticket 01), so the routing needs a visible one to carry it.
    let presentation = BackdropPresentationSpec {
        split_resize: BackdropStateStyle {
            border: BackdropColor::Semantic(PresentationColor::Accent),
            ..BackdropPresentationSpec::default().split_resize
        },
        ..BackdropPresentationSpec::default()
    };
    let surfaces = [
        BackdropSurface {
            key: BackdropSurfaceKey::Window(LogicalWindowId(2)),
            state: BackdropState::Maximized,
            rect: Rect::new(0.0, 25.0, 1000.0, 775.0),
            corner_radius: 10.0,
        },
        BackdropSurface {
            key: BackdropSurfaceKey::SplitResize,
            state: BackdropState::SplitResize,
            rect: Rect::new(10.0, 10.0, 200.0, 200.0),
            corner_radius: 16.0,
        },
    ];
    let routing = route_backdrop_surfaces(&presentation, &surfaces);
    assert_eq!(routing.band.len(), 2);
    assert!(
        routing
            .band
            .iter()
            .any(|surface| surface.state == BackdropState::Maximized),
        "maximized is a resident band on the Underlay"
    );
    assert!(
        routing.overlay.is_empty(),
        "the Floating overlay keeps no resident state"
    );
}

/// Scheme A (`window-drag-redesign` §2.3) keeps this test's contract — one
/// drag rectangle is never painted by both presenters — while moving which
/// presenter owns the paint: a drag state's colour is the overlay's veil and
/// has to sit above the real windows, so the BelowNormal band paints no drag
/// state at all.
#[test]
fn a_drag_state_splits_its_band_tint_and_overlay_outline() {
    let mut presentation = BackdropPresentationSpec::default();
    presentation.drag_target.background = BackdropColor::Rgba(1, 2, 3, 255);
    let surfaces = [BackdropSurface {
        key: BackdropSurfaceKey::Window(LogicalWindowId(2)),
        state: BackdropState::DragTarget,
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        corner_radius: 16.0,
    }];
    let routing = route_backdrop_surfaces(&presentation, &surfaces);
    assert!(routing.band.is_empty());
    assert_eq!(routing.overlay.len(), 1);

    // Without the tint the state has nothing at all: a candidate nobody
    // hovers draws neither a band nor an outline.
    presentation.drag_target.background = BackdropColor::None;
    let routing = route_backdrop_surfaces(&presentation, &surfaces);
    assert!(routing.band.is_empty());
    assert!(routing.overlay.is_empty());
}

#[test]
fn disabled_states_route_nowhere() {
    let surfaces = [BackdropSurface {
        key: BackdropSurfaceKey::Window(LogicalWindowId(1)),
        state: BackdropState::DragSource,
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        corner_radius: 16.0,
    }];
    // `enabled = false` clears both configured colours of every state, so the
    // drag source has neither a band tint nor an overlay outline.
    let presentation = BackdropPresentationSpec::from_config(&crate::legacy::BackdropConfig {
        enabled: false,
        ..crate::legacy::BackdropConfig::default()
    });
    let routing = route_backdrop_surfaces(&presentation, &surfaces);
    assert!(routing.band.is_empty());
    assert!(routing.overlay.is_empty());
}

#[test]
fn disabled_feature_and_unknown_windows_produce_no_surface() {
    let tree = tree();
    let presentation = BackdropPresentationSpec::from_config(&crate::legacy::BackdropConfig {
        enabled: false,
        ..crate::legacy::BackdropConfig::default()
    });
    assert!(
        backdrop_surfaces(&tree, screen(), screen(), &presentation, &drag_source(1)).is_empty()
    );
    assert!(
        backdrop_surfaces(
            &tree,
            screen(),
            screen(),
            &BackdropPresentationSpec::default(),
            &drag_source(99)
        )
        .is_empty()
    );
}

#[test]
fn focused_border_uses_the_singleton_key_and_yields_to_drag_and_maximize() {
    let tree = tree();
    let presentation = BackdropPresentationSpec::default();
    let candidates = BackdropCandidates {
        focused: Some(LogicalWindowId(1)),
        ..BackdropCandidates::default()
    };
    let surfaces = backdrop_surfaces(&tree, screen(), screen(), &presentation, &candidates);
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].key, BackdropSurfaceKey::Focused);
    assert_eq!(surfaces[0].state, BackdropState::Focused);
    assert_eq!(surfaces[0].rect.origin.x, 0.0);
    assert_eq!(surface_window(&surfaces[0]), None);

    let dragged = BackdropCandidates {
        focused: Some(LogicalWindowId(1)),
        drag_source: Some(LogicalWindowId(2)),
        ..BackdropCandidates::default()
    };
    let dragged_surfaces = backdrop_surfaces(&tree, screen(), screen(), &presentation, &dragged);
    assert!(
        dragged_surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Focused),
        "drag states outrank the focused border"
    );

    let maximized = BackdropCandidates {
        focused: Some(LogicalWindowId(1)),
        maximized: Some(LogicalWindowId(1)),
        ..BackdropCandidates::default()
    };
    let maximized_surfaces =
        backdrop_surfaces(&tree, screen(), screen(), &presentation, &maximized);
    assert_eq!(maximized_surfaces.len(), 1);
    assert_eq!(maximized_surfaces[0].state, BackdropState::Maximized);
}
