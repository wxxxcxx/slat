use super::plan::{HandlePlan, UnderlayPlan, handle_z, panel_frame, panel_layer_rect, union};
use spool_domain::{
    BackdropColor, BackdropPresentationSpec, BackdropState, BackdropSurface, BackdropSurfaceKey,
    InteractionPresentationSpec, NodeId, Rect, SplitDividerPresentationSpec, SplitDividerState,
    SplitHandlePlacement, SplitOrientation, WindowId,
};

fn surface(key: BackdropSurfaceKey, state: BackdropState, rect: Rect) -> BackdropSurface {
    BackdropSurface {
        key,
        state,
        rect,
        corner_radius: 16.0,
    }
}

fn focus(window: u32, rect: Rect) -> BackdropSurface {
    surface(
        BackdropSurfaceKey::Window(WindowId(window)),
        BackdropState::Focus,
        rect,
    )
}

fn placement(orientation: SplitOrientation, handle: Rect) -> SplitHandlePlacement {
    SplitHandlePlacement {
        split_id: NodeId(3),
        left_child_index: 0,
        orientation,
        handle_rect: handle,
        parent_rect: Rect::new(0.0, 0.0, 1000.0, 800.0),
        available_length: 1000.0,
        state: SplitDividerState::Idle,
        seam_gap: 12.0,
    }
}

fn empty_handles() -> HandlePlan {
    HandlePlan::default()
}

// ---- Band planning (unchanged rules, now shared with handles). ----

#[test]
fn a_key_owns_exactly_one_layer_and_the_last_surface_wins() {
    let presentation = BackdropPresentationSpec::default();
    let key = BackdropSurfaceKey::Window(WindowId(1));
    let mut plan = UnderlayPlan::default();
    assert!(plan.replace(
        &presentation,
        &[
            surface(
                key,
                BackdropState::DragTarget,
                Rect::new(0.0, 0.0, 10.0, 10.0)
            ),
            surface(key, BackdropState::Focus, Rect::new(0.0, 0.0, 20.0, 20.0)),
        ],
    ));
    assert_eq!(plan.len(), 1);
    assert_eq!(
        plan.focus().map(|layer| layer.surface.rect.size.width),
        Some(20.0)
    );
}

#[test]
fn distinct_keys_become_distinct_layers() {
    let presentation = BackdropPresentationSpec::default();
    let mut plan = UnderlayPlan::default();
    plan.replace(
        &presentation,
        &[
            focus(1, Rect::new(0.0, 0.0, 100.0, 100.0)),
            surface(
                BackdropSurfaceKey::SplitResize,
                BackdropState::SplitResize,
                Rect::new(100.0, 0.0, 50.0, 100.0),
            ),
        ],
    );
    assert_eq!(plan.len(), 2);
    assert_eq!(plan.keys().len(), 2);
}

#[test]
fn a_surface_with_no_band_paint_produces_no_layer() {
    let presentation = BackdropPresentationSpec::default();
    let mut plan = UnderlayPlan::default();
    // The default drag band keeps no border and has no background; its
    // outline belongs to the Floating overlay.
    assert!(!plan.replace(
        &presentation,
        &[surface(
            BackdropSurfaceKey::Window(WindowId(4)),
            BackdropState::DragSource,
            Rect::new(0.0, 0.0, 100.0, 100.0),
        )],
    ));
    assert!(plan.is_empty());

    // A configured tint gives the drag band something to draw.
    let mut tinted = BackdropPresentationSpec::default();
    tinted.drag_source.background = BackdropColor::Rgba(255, 255, 255, 32);
    assert!(plan.replace(
        &tinted,
        &[surface(
            BackdropSurfaceKey::Window(WindowId(4)),
            BackdropState::DragSource,
            Rect::new(0.0, 0.0, 100.0, 100.0),
        )],
    ));
    assert_eq!(plan.len(), 1);
}

#[test]
fn an_unchanged_plan_reports_reuse_and_an_empty_plan_clears_it() {
    let presentation = BackdropPresentationSpec::default();
    let surfaces = [focus(1, Rect::new(0.0, 0.0, 100.0, 100.0))];
    let mut plan = UnderlayPlan::default();
    assert!(plan.replace(&presentation, &surfaces));
    assert!(
        !plan.replace(&presentation, &surfaces),
        "an unchanged surface set must reuse every layer"
    );
    assert!(plan.replace(&presentation, &[]));
    assert!(plan.is_empty());
}

#[test]
fn the_panel_frame_is_the_union_of_its_bands() {
    let presentation = BackdropPresentationSpec::default();
    let mut plan = UnderlayPlan::default();
    assert_eq!(panel_frame(&plan, &empty_handles()), None);
    plan.replace(
        &presentation,
        &[
            focus(1, Rect::new(20.0, 30.0, 100.0, 50.0)),
            surface(
                BackdropSurfaceKey::SplitResize,
                BackdropState::SplitResize,
                Rect::new(0.0, 10.0, 40.0, 200.0),
            ),
        ],
    );
    assert_eq!(
        panel_frame(&plan, &empty_handles()),
        Some(Rect::new(0.0, 10.0, 120.0, 200.0))
    );
    assert_eq!(
        union(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rect::new(0.0, 0.0, 10.0, 10.0)
        ),
        Rect::new(0.0, 0.0, 10.0, 10.0)
    );
}

#[test]
fn a_band_keeps_its_geometry_inside_a_larger_panel() {
    // Engine coordinates are top-left; the layer's y is measured from the
    // panel's bottom edge.
    assert_eq!(
        panel_layer_rect(
            Rect::new(120.0, 130.0, 100.0, 50.0),
            Rect::new(100.0, 100.0, 400.0, 300.0),
        ),
        Rect::new(20.0, 300.0 - 30.0 - 50.0, 100.0, 50.0)
    );
}

#[test]
fn an_idle_space_draws_no_layer_and_installs_no_shape() {
    // No surfaces, no handles: the panel frame is empty, so `refresh`
    // clears the resident panel instead of drawing. The same pure facts
    // that drive that path are asserted here.
    let presentation = BackdropPresentationSpec::default();
    let mut plan = UnderlayPlan::default();
    let handles = HandlePlan::default();
    assert!(!plan.replace(&presentation, &[]));
    assert!(plan.is_empty());
    assert_eq!(panel_frame(&plan, &handles), None);
    assert_eq!(handles.input_rects(), Vec::new());

    // The shape model agrees: no handles is an empty desired shape, which
    // the installer turns into "every click passes through".
    let shape = crate::input_shape::ShapeModel::new(Rect::new(0.0, 0.0, 100.0, 100.0));
    assert_eq!(shape.desired(), Vec::<Rect>::new());
}

#[test]
fn the_band_layer_set_is_exactly_the_surface_set() {
    let presentation = BackdropPresentationSpec::default();
    let focus_key = BackdropSurfaceKey::Window(WindowId(1));
    let resize_key = BackdropSurfaceKey::SplitResize;
    let mut plan = UnderlayPlan::default();
    plan.replace(
        &presentation,
        &[
            focus(1, Rect::new(0.0, 0.0, 100.0, 100.0)),
            surface(
                resize_key,
                BackdropState::SplitResize,
                Rect::new(100.0, 0.0, 50.0, 100.0),
            ),
        ],
    );
    let drawn: Vec<(BackdropSurfaceKey, BackdropState)> = plan
        .iter()
        .map(|(key, layer)| (*key, layer.surface.state))
        .collect();
    assert_eq!(
        drawn,
        vec![
            (focus_key, BackdropState::Focus),
            (resize_key, BackdropState::SplitResize),
        ],
        "one layer per resident member, with no extra or missing key"
    );
}

#[test]
fn the_maximized_border_disappears_when_the_mode_ends() {
    let presentation = BackdropPresentationSpec::default();
    let window_key = BackdropSurfaceKey::Window(WindowId(7));
    let mut plan = UnderlayPlan::default();
    assert!(plan.replace(
        &presentation,
        &[surface(
            window_key,
            BackdropState::Maximized,
            Rect::new(0.0, 25.0, 1000.0, 750.0),
        )],
    ));
    assert!(
        plan.iter()
            .any(|(_, layer)| layer.surface.state == BackdropState::Maximized),
        "maximize draws its border layer"
    );

    // The first layout pass after maximize ends presents the same key in a
    // band state: the border layer must be gone from that pass's set.
    assert!(plan.replace(
        &presentation,
        &[surface(
            window_key,
            BackdropState::Focus,
            Rect::new(0.0, 25.0, 500.0, 400.0),
        )],
    ));
    assert!(
        plan.iter()
            .all(|(_, layer)| layer.surface.state != BackdropState::Maximized),
        "the maximized border layer must disappear as soon as the mode ends"
    );

    // A fully empty pass leaves no layer at all.
    assert!(plan.replace(&presentation, &[]));
    assert!(plan.is_empty());
}

#[test]
fn the_maximized_border_is_a_band_layer_above_the_panel_frame() {
    // The real window is inset by the ring, so its border layer is larger
    // than the window and the window never covers it (ADR-0038 §6).
    let presentation = BackdropPresentationSpec::default();
    let visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let window = spool_domain::maximize_target_rect(visible, 6.0);
    let mut plan = UnderlayPlan::default();
    assert!(plan.replace(
        &presentation,
        &[surface(
            BackdropSurfaceKey::Window(WindowId(7)),
            BackdropState::Maximized,
            visible,
        )],
    ));
    assert_eq!(plan.len(), 1, "maximized is an Underlay band now");
    let border = plan.iter().next().map(|(_, layer)| layer).unwrap();
    assert_eq!(border.surface.state, BackdropState::Maximized);
    assert_eq!(border.surface.rect, visible);
    assert!(border.style.border.is_some());
    assert!(border.style.background.is_none());
    assert!(
        border.surface.rect.contains_rect(window)
            && border.surface.rect.size.width > window.size.width
            && border.surface.rect.size.height > window.size.height,
        "the border layer must not be fully covered by the window"
    );
    assert_eq!(
        panel_frame(&plan, &empty_handles()),
        Some(visible),
        "the panel covers the ring"
    );
    assert!(
        presentation
            .overlay_paint(BackdropState::Maximized)
            .is_none(),
        "the Floating overlay no longer draws maximized"
    );
}

#[test]
fn every_band_state_shares_one_panel_level_and_behavior() {
    // A merged panel has one window level and one collection behaviour, so
    // every Band state must agree on both. The focus state is the panel's
    // declared level; a differing band state would be a visual change this
    // ticket may not make silently.
    let presentation = BackdropPresentationSpec::default();
    for state in BackdropState::ALL {
        let Some(style) = presentation.band_style(state) else {
            continue;
        };
        assert_eq!(
            style.window_level, presentation.focus.window_level,
            "{state:?}"
        );
        assert_eq!(
            style.collection_behavior, presentation.collection_behavior,
            "{state:?}"
        );
    }
}

// ---- Handle planning and input shape. ----

#[test]
fn the_input_shape_is_exactly_the_split_handle_rectangles() {
    let mut handles = HandlePlan::default();
    let split_rect = Rect::new(200.0, 30.0, 8.0, 64.0);
    handles.replace_splits(&[placement(SplitOrientation::Horizontal, split_rect)]);
    assert_eq!(handles.input_rects(), vec![split_rect]);

    // A band over the same Space never joins the shape, even though the
    // panel frame must cover it.
    let presentation = BackdropPresentationSpec::default();
    let mut plan = UnderlayPlan::default();
    let band_rect = Rect::new(0.0, 0.0, 1000.0, 800.0);
    plan.replace(&presentation, &[focus(1, band_rect)]);
    assert!(!handles.input_rects().contains(&band_rect));
    assert_eq!(
        panel_frame(&plan, &handles),
        Some(Rect::new(0.0, 0.0, 1000.0, 800.0))
    );
}

#[test]
fn no_split_handles_produce_no_input_rectangles() {
    let mut handles = HandlePlan::default();
    assert!(handles.is_empty());
    assert_eq!(handles.input_rects(), Vec::new());
    let split = placement(SplitOrientation::Horizontal, Rect::new(0.0, 0.0, 8.0, 64.0));
    assert!(handles.replace_splits(std::slice::from_ref(&split)));
    assert!(!handles.replace_splits(std::slice::from_ref(&split)));
    assert_eq!(handles.input_rects(), vec![split.handle_rect]);
    let mut clears = HandlePlan::default();
    clears.replace_splits(std::slice::from_ref(&split));
    clears.replace_splits(&[]);
    assert!(clears.is_empty());
    assert_eq!(clears.input_rects(), Vec::new());
}

/// Ticket 02: the painted line is thinner than the hot zone, but the input
/// shape keeps the whole hot zone — shrinking it to the line would make most of
/// the seam unreachable.
#[test]
fn the_input_shape_keeps_the_whole_hot_zone_not_the_thin_line() {
    let spec = SplitDividerPresentationSpec::default();
    let seam = placement(
        SplitOrientation::Horizontal,
        Rect::new(494.0, 0.0, 12.0, 800.0),
    );
    let mut handles = HandlePlan::default();
    handles.replace_splits(std::slice::from_ref(&seam));
    assert_eq!(handles.input_rects(), vec![seam.handle_rect]);
    assert_ne!(
        handles.input_rects(),
        vec![super::divider::line_rect(&seam, spec)],
        "the shape must not shrink to the painted line"
    );
}

/// Two boundaries in one Space keep two members, one layer each.
#[test]
fn two_boundaries_keep_two_handle_members() {
    let mut second = placement(
        SplitOrientation::Vertical,
        Rect::new(20.0, 396.0, 960.0, 12.0),
    );
    second.split_id = NodeId(4);
    let mut handles = HandlePlan::default();
    handles.replace_splits(&[
        placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        ),
        second,
    ]);
    assert_eq!(handles.splits().count(), 2);
    assert_eq!(handles.input_rects().len(), 2);
}

#[test]
fn an_unchanged_split_set_reuses_every_layer() {
    let mut handles = HandlePlan::default();
    let split = placement(SplitOrientation::Vertical, Rect::new(10.0, 10.0, 64.0, 8.0));
    assert!(handles.replace_splits(std::slice::from_ref(&split)));
    assert!(!handles.replace_splits(std::slice::from_ref(&split)));
    assert_eq!(handles.input_rects(), vec![split.handle_rect]);
}

#[test]
fn a_split_handle_outside_every_band_expands_the_panel_frame() {
    let presentation = BackdropPresentationSpec::default();
    let mut plan = UnderlayPlan::default();
    plan.replace(
        &presentation,
        &[focus(1, Rect::new(100.0, 100.0, 200.0, 100.0))],
    );
    let mut handles = HandlePlan::default();
    handles.replace_splits(&[placement(
        SplitOrientation::Horizontal,
        Rect::new(500.0, 400.0, 8.0, 64.0),
    )]);
    assert_eq!(
        panel_frame(&plan, &handles),
        Some(Rect::new(100.0, 100.0, 408.0, 364.0)),
        "the panel must grow to draw a handle that no band contains"
    );

    // A Space with only handles still needs a panel; without either, none.
    let mut handles_only = HandlePlan::default();
    handles_only.replace_splits(&[placement(
        SplitOrientation::Vertical,
        Rect::new(5.0, 6.0, 64.0, 8.0),
    )]);
    assert_eq!(
        panel_frame(&UnderlayPlan::default(), &handles_only),
        Some(Rect::new(5.0, 6.0, 64.0, 8.0))
    );
    assert_eq!(
        panel_frame(&UnderlayPlan::default(), &HandlePlan::default()),
        None
    );
}

#[test]
fn handle_layers_sit_above_every_band_layer() {
    let presentation = InteractionPresentationSpec::default();
    assert!(handle_z(0, presentation.handle_layer_z) > 0.0);
    for band_count in 1..5 {
        let last_band_z = (band_count - 1) as f64;
        assert!(
            handle_z(band_count, presentation.handle_layer_z) > last_band_z,
            "{band_count} bands"
        );
    }
}
