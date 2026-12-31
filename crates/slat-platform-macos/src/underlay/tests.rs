use super::plan::{UnderlayPlan, panel_frame, panel_layer_rect, union};
use crate::legacy::{
    BACKDROP_MAXIMIZED_BORDER_WIDTH, BACKDROP_MAXIMIZED_GLOW_RADIUS, BackdropColor,
    BackdropPresentationSpec, BackdropState, BackdropStateStyle, BackdropSurface,
    BackdropSurfaceKey, LayoutPadding, LogicalWindowId, PresentationColor, Rect,
    maximize_target_rect, maximized_border_rect,
};

fn surface(key: BackdropSurfaceKey, state: BackdropState, rect: Rect) -> BackdropSurface {
    BackdropSurface {
        key,
        state,
        rect,
        corner_radius: 16.0,
    }
}

/// A band that always paints: the maximized ring, on a per-window key.
fn band(window: u64, rect: Rect) -> BackdropSurface {
    surface(
        BackdropSurfaceKey::Window(LogicalWindowId(window)),
        BackdropState::Maximized,
        rect,
    )
}

/// The default presentation with the `SplitResize` band opted back in. The
/// default style is invisible (split-handle-polish ticket 01), so the layer
/// planning tests that use a resize surface need one that paints.
fn with_resize_band() -> BackdropPresentationSpec {
    BackdropPresentationSpec {
        split_resize: BackdropStateStyle {
            border: BackdropColor::Semantic(PresentationColor::Accent),
            ..BackdropPresentationSpec::default().split_resize
        },
        ..BackdropPresentationSpec::default()
    }
}

// ---- Band planning (the Underlay keeps bands only; ADR-0045). ----

#[test]
fn a_key_owns_exactly_one_layer_and_the_last_surface_wins() {
    let presentation = BackdropPresentationSpec::default();
    let key = BackdropSurfaceKey::Window(LogicalWindowId(1));
    let mut plan = UnderlayPlan::default();
    assert!(plan.replace(
        &presentation,
        &[
            surface(
                key,
                BackdropState::DragTarget,
                Rect::new(0.0, 0.0, 10.0, 10.0)
            ),
            surface(
                key,
                BackdropState::Maximized,
                Rect::new(0.0, 0.0, 20.0, 20.0),
            ),
        ],
    ));
    assert_eq!(plan.len(), 1);
    assert_eq!(
        plan.iter()
            .next()
            .map(|(_, layer)| layer.surface.rect.size.width),
        Some(20.0)
    );
}

#[test]
fn distinct_keys_become_distinct_layers() {
    let presentation = with_resize_band();
    let mut plan = UnderlayPlan::default();
    plan.replace(
        &presentation,
        &[
            band(1, Rect::new(0.0, 0.0, 100.0, 100.0)),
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
    // A drag state is the Floating overlay's paint as a whole (scheme A,
    // `window-drag-redesign` §2.3): the band draws none of it, and a
    // configured drag veil does not change that — it has to sit above the
    // real windows, which a BelowNormal band cannot.
    assert!(!plan.replace(
        &presentation,
        &[surface(
            BackdropSurfaceKey::Window(LogicalWindowId(4)),
            BackdropState::DragSource,
            Rect::new(0.0, 0.0, 100.0, 100.0),
        )],
    ));
    assert!(plan.is_empty());
    let mut veiled = BackdropPresentationSpec::default();
    veiled.drag_source.background = BackdropColor::Rgba(255, 255, 255, 32);
    assert!(!plan.replace(
        &veiled,
        &[surface(
            BackdropSurfaceKey::Window(LogicalWindowId(4)),
            BackdropState::DragSource,
            Rect::new(0.0, 0.0, 100.0, 100.0),
        )],
    ));
    assert!(
        plan.is_empty(),
        "a configured drag veil never reaches the band"
    );

    // A configured tint on a band state gives the band something to draw.
    let mut tinted = BackdropPresentationSpec::default();
    tinted.split_resize.background = BackdropColor::Rgba(255, 255, 255, 32);
    assert!(plan.replace(
        &tinted,
        &[surface(
            BackdropSurfaceKey::SplitResize,
            BackdropState::SplitResize,
            Rect::new(0.0, 0.0, 100.0, 100.0),
        )],
    ));
    assert_eq!(plan.len(), 1);
}

#[test]
fn an_unchanged_plan_reports_reuse_and_an_empty_plan_clears_it() {
    let presentation = BackdropPresentationSpec::default();
    let surfaces = [band(1, Rect::new(0.0, 0.0, 100.0, 100.0))];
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
    let presentation = with_resize_band();
    let mut plan = UnderlayPlan::default();
    assert_eq!(panel_frame(&plan), None);
    plan.replace(
        &presentation,
        &[
            band(1, Rect::new(20.0, 30.0, 100.0, 50.0)),
            surface(
                BackdropSurfaceKey::SplitResize,
                BackdropState::SplitResize,
                Rect::new(0.0, 10.0, 40.0, 200.0),
            ),
        ],
    );
    assert_eq!(
        panel_frame(&plan),
        Some(Rect::new(0.0, 10.0, 132.0, 200.0)),
        "the panel includes the maximized border's glow halo"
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
    // No surfaces: the panel frame is empty, so `refresh` clears the resident
    // panel instead of drawing. The same pure facts that drive that path are
    // asserted here.
    let presentation = BackdropPresentationSpec::default();
    let mut plan = UnderlayPlan::default();
    assert!(!plan.replace(&presentation, &[]));
    assert!(plan.is_empty());
    assert_eq!(panel_frame(&plan), None);

    // The Underlay installs no shape at all, so every click passes through.
    let shape = crate::input_shape::ShapeModel::new(Rect::new(0.0, 0.0, 100.0, 100.0));
    assert_eq!(shape.desired(), Vec::<Rect>::new());
}

#[test]
fn the_band_layer_set_is_exactly_the_surface_set() {
    let presentation = with_resize_band();
    let window_key = BackdropSurfaceKey::Window(LogicalWindowId(1));
    let resize_key = BackdropSurfaceKey::SplitResize;
    let mut plan = UnderlayPlan::default();
    plan.replace(
        &presentation,
        &[
            band(1, Rect::new(0.0, 0.0, 100.0, 100.0)),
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
            (window_key, BackdropState::Maximized),
            (resize_key, BackdropState::SplitResize),
        ],
        "one layer per resident member, with no extra or missing key"
    );
}

#[test]
fn the_maximized_border_disappears_when_the_mode_ends() {
    let presentation = BackdropPresentationSpec::default();
    let window_key = BackdropSurfaceKey::Window(LogicalWindowId(7));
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

    // The first layout pass after maximize ends presents no surface: the
    // border layer must be gone from that pass's set.
    assert!(plan.replace(&presentation, &[]));
    assert!(
        plan.iter()
            .all(|(_, layer)| layer.surface.state != BackdropState::Maximized),
        "the maximized border layer must disappear as soon as the mode ends"
    );

    // A fully empty pass leaves no layer at all.
    assert!(plan.is_empty());
}

#[test]
fn the_maximized_border_is_a_band_layer_above_the_panel_frame() {
    // The real window is inset by the ring, so its border layer is larger
    // than the window and the window never covers it (ADR-0038 §6).
    let presentation = BackdropPresentationSpec::default();
    let visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let padding = LayoutPadding::default();
    let container_padding = 6.0;
    let window = maximize_target_rect(visible, padding, container_padding);
    let border_rect = maximized_border_rect(
        visible,
        padding,
        container_padding,
        BACKDROP_MAXIMIZED_BORDER_WIDTH,
    );
    let mut plan = UnderlayPlan::default();
    assert!(plan.replace(
        &presentation,
        &[surface(
            BackdropSurfaceKey::Window(LogicalWindowId(7)),
            BackdropState::Maximized,
            border_rect,
        )],
    ));
    assert_eq!(plan.len(), 1, "maximized is an Underlay band now");
    let border = plan.iter().next().map(|(_, layer)| layer).unwrap();
    assert_eq!(border.surface.state, BackdropState::Maximized);
    assert_eq!(border.surface.rect, border_rect);
    assert!(border.style.border.is_some());
    assert!(border.style.border_width >= 4.0);
    assert!(
        border
            .style
            .glow()
            .is_some_and(|(radius, opacity)| radius > 0.0 && opacity > 0.0),
        "the maximized border carries a soft glow from the domain token"
    );
    assert!(border.style.background.is_none());
    assert!(visible.contains_rect(border.surface.rect));
    assert!(
        border.surface.rect.contains_rect(window)
            && border.surface.rect.size.width > window.size.width
            && border.surface.rect.size.height > window.size.height,
        "the border layer must not be fully covered by the window"
    );
    let expected_panel = Rect::new(
        border_rect.origin.x - BACKDROP_MAXIMIZED_GLOW_RADIUS,
        border_rect.origin.y - BACKDROP_MAXIMIZED_GLOW_RADIUS,
        border_rect.size.width + BACKDROP_MAXIMIZED_GLOW_RADIUS * 2.0,
        border_rect.size.height + BACKDROP_MAXIMIZED_GLOW_RADIUS * 2.0,
    );
    assert_eq!(
        panel_frame(&plan),
        Some(expected_panel),
        "the panel includes the glow radius so the shadow is not clipped"
    );
    assert!(
        panel_frame(&plan).is_some_and(|panel| panel.contains_rect(border_rect)),
        "the border layer stays inside its panel"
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
    // every band state must agree on both. The shared level is the panel's
    // declared level; a differing band state would be a visual change no
    // ticket may make silently.
    let presentation = BackdropPresentationSpec::default();
    for state in BackdropState::ALL {
        let Some(style) = presentation.band_style(state) else {
            continue;
        };
        assert_eq!(
            style.window_level,
            crate::legacy::BACKDROP_BAND_WINDOW_LEVEL,
            "{state:?}"
        );
        assert_eq!(
            style.collection_behavior, presentation.collection_behavior,
            "{state:?}"
        );
    }
}

// ---- ADR-0045: the Underlay keeps no handle member and no input shape. ----

#[test]
fn a_handle_rectangle_never_enlarges_the_panel_frame() {
    // The divider used to expand the panel so it could draw outside every
    // band. The Overlay owns the divider now, so the panel frame is exactly
    // the band union — and a Space with no band has no panel at all.
    let presentation = with_resize_band();
    let mut plan = UnderlayPlan::default();
    plan.replace(
        &presentation,
        &[surface(
            BackdropSurfaceKey::Window(LogicalWindowId(1)),
            BackdropState::SplitResize,
            Rect::new(100.0, 100.0, 200.0, 100.0),
        )],
    );
    assert_eq!(
        panel_frame(&plan),
        Some(Rect::new(100.0, 100.0, 200.0, 100.0)),
        "the divider hot zone must not grow the panel"
    );
    assert_eq!(panel_frame(&UnderlayPlan::default()), None);
}

#[test]
fn only_the_maximized_band_requests_a_soft_glow() {
    let presentation = BackdropPresentationSpec::default();
    let maximized = presentation
        .band_style(BackdropState::Maximized)
        .expect("maximized is an Underlay band");
    assert_eq!(
        maximized.glow(),
        Some((
            crate::legacy::BACKDROP_MAXIMIZED_GLOW_RADIUS,
            crate::legacy::BACKDROP_MAXIMIZED_GLOW_OPACITY
        ))
    );
    for state in [
        BackdropState::DragSource,
        BackdropState::DragTarget,
        BackdropState::DragTargetActive,
        BackdropState::SplitResize,
    ] {
        let style = presentation.surface_style(state);
        assert_eq!(style.glow(), None, "{state:?}");
    }
}

#[test]
fn focused_layer_animates_only_when_reused_and_moved_within_a_space() {
    let panel_src = include_str!("panel.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    let animate_src = include_str!("animate.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    let transition_src = include_str!("transition.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    assert!(animate_src.contains("CABasicAnimation::animationWithKeyPath"));
    assert!(transition_src.contains("BACKDROP_FOCUSED_TRANSITION_DURATION_MS"));
    assert!(animate_src.contains("kCAMediaTimingFunctionEaseOut"));
    assert!(
        panel_src.contains("previous_focused.filter"),
        "only an already-existing Focused layer may animate; a new layer lands in place"
    );
    assert!(
        panel_src.contains("BackdropSurfaceKey::Focused"),
        "the animation is scoped to the Focused singleton"
    );
    assert!(
        animate_src.contains("presentationLayer"),
        "mid-flight transitions read presentationLayer to redirect smoothly"
    );
}

#[test]
fn layer_rect_round_trips_between_engine_and_panel_coordinates() {
    let panel = Rect::new(100.0, 40.0, 1200.0, 800.0);
    let engine = Rect::new(260.0, 110.0, 420.0, 310.0);
    let local = super::plan::panel_layer_rect(engine, panel);
    let round_trip = super::plan::layer_rect_to_engine(local, panel);
    assert_eq!(round_trip, engine);
}

#[test]
fn focus_to_maximize_reuses_the_same_focused_key_and_pads_transition_panel_for_glow() {
    let presentation = BackdropPresentationSpec::default();
    let focused_rect = Rect::new(0.0, 25.0, 500.0, 775.0);
    let max_rect = Rect::new(4.0, 29.0, 992.0, 767.0);
    let mut plan = UnderlayPlan::default();
    assert!(plan.replace(
        &presentation,
        &[surface(
            BackdropSurfaceKey::Focused,
            BackdropState::Focused,
            focused_rect,
        )],
    ));
    assert_eq!(plan.keys(), vec![BackdropSurfaceKey::Focused]);
    let focused_style = presentation
        .band_style(BackdropState::Focused)
        .expect("focused band style");

    // Entering Maximize keeps the same `Focused` key while changing state/rect.
    assert!(plan.replace(
        &presentation,
        &[surface(
            BackdropSurfaceKey::Focused,
            BackdropState::Maximized,
            max_rect,
        )],
    ));
    assert_eq!(plan.keys(), vec![BackdropSurfaceKey::Focused]);
    let target_panel = panel_frame(&plan).expect("maximized panel frame");
    let transition =
        super::animate::transition_panel_frame(focused_rect, focused_style, target_panel);
    let glow = crate::legacy::BACKDROP_MAXIMIZED_GLOW_RADIUS;
    assert!(transition.origin.x <= max_rect.origin.x - glow);
    assert!(transition.origin.y <= max_rect.origin.y - glow);
    assert!(
        transition.origin.x + transition.size.width
            >= max_rect.origin.x + max_rect.size.width + glow
    );
    assert!(
        transition.origin.y + transition.size.height
            >= max_rect.origin.y + max_rect.size.height + glow
    );
}

#[test]
fn right_to_left_transition_samples_in_engine_space_without_snapping_left() {
    let style = BackdropPresentationSpec::default()
        .band_style(BackdropState::Focused)
        .expect("focused band style");
    let right_obsidian = Rect::new(720.0, 30.0, 720.0, 870.0);
    let left_telegram = Rect::new(0.0, 30.0, 500.0, 870.0);
    let transition = super::animate::ActiveFocusTransition {
        from_rect: right_obsidian,
        to_rect: left_telegram,
        from_style: style,
        from_corner_radius: 14.0,
        to_corner_radius: 14.0,
        started_at: std::time::Instant::now(),
        duration: 0.18,
    };

    // Immediate redirect before Core Animation commits must start at the right
    // window, never at x=0 (left edge of the expanded union panel).
    let (at_start, _) = transition.sample_at_elapsed(0.0).expect("active at t=0");
    assert_eq!(at_start, right_obsidian);

    let (at_mid, _) = transition
        .sample_at_elapsed(0.09)
        .expect("active at midpoint");
    assert!(at_mid.origin.x > left_telegram.origin.x && at_mid.origin.x < right_obsidian.origin.x);
    assert!(
        at_mid.size.width > left_telegram.size.width
            && at_mid.size.width < right_obsidian.size.width
    );

    assert!(transition.sample_at_elapsed(0.18).is_none());
}

#[test]
fn underlay_resize_defers_display_and_skips_unchanged_reapply() {
    let panel_src = include_str!("panel.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    let lifecycle_src = include_str!("lifecycle.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    assert!(
        !panel_src.contains("engine_rect_to_appkit(frame), true)"),
        "resizing the panel with display:true flashes the old layer rect before the transition attaches"
    );
    assert!(
        panel_src.contains("CATransaction::begin()"),
        "panel resize, model placement and CA animations must commit atomically"
    );
    assert!(
        lifecycle_src.contains("if needs_apply"),
        "identical consecutive plans must not re-apply and restart in-flight focus animations"
    );
}
