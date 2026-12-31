use super::backdrop::BackdropPresentationSpec;
use super::primitives::PresentationWindowLevel;
use super::standin::{
    StandInControlsPresentationSpec, StandInPresentationSpec, StandInResidentChromeSpec,
    standin_resident_chrome_layout,
};
use super::toast::{
    TOAST_BACKGROUND_ALPHA, TOAST_CORNER_RADIUS, TOAST_EDGE_INSET, TOAST_FADE_DURATION_MS,
    TOAST_FONT_SIZE_RATIO, TOAST_MIN_WIDTH, TOAST_PADDING_X, TOAST_PADDING_Y,
    TOAST_SHADOW_OFFSET_Y, TOAST_SHADOW_OPACITY, TOAST_SHADOW_RADIUS, TOAST_SINGLE_LINE_HEIGHT,
    TOAST_STROKE_COLOR, TOAST_STROKE_WIDTH_OFF, TOAST_TOP_INSET, TOAST_TWO_LINE_HEIGHT,
    ToastPresentationSpec, ToastWindowPresentationSpec,
};
use slat_core::Rect;
use slat_platform_api::legacy::{BackdropColor, BackdropState, PresentationColor, ToastConfig};
use slat_platform_api::{
    StandInControl, StandInControlState, StandInControlsPresentation, ToastText,
};

#[test]
fn configured_backdrop_colors_replace_only_the_configured_state() {
    let config = slat_platform_api::legacy::BackdropConfig {
        enabled: true,
        drag_source: slat_platform_api::legacy::BackdropStateConfig {
            background: BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44),
            border: BackdropColor::Semantic(PresentationColor::Accent),
        },
        ..slat_platform_api::legacy::BackdropConfig::default()
    };
    let presentation = BackdropPresentationSpec::from_config(&config);
    let source = presentation.style(BackdropState::DragSource);
    assert_eq!(
        source.background,
        BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44)
    );
    assert_eq!(
        source.border,
        BackdropColor::Semantic(PresentationColor::Accent)
    );
    assert_eq!(
        presentation.style(BackdropState::DragTarget).border,
        BackdropPresentationSpec::default()
            .style(BackdropState::DragTarget)
            .border
    );

    let disabled =
        BackdropPresentationSpec::from_config(&slat_platform_api::legacy::BackdropConfig {
            enabled: false,
            ..slat_platform_api::legacy::BackdropConfig::default()
        });
    for state in BackdropState::ALL {
        assert!(!disabled.style(state).is_visible(), "{state:?}");
    }
}

#[test]
fn backdrop_layers_split_band_and_floating_overlay_paints() {
    let backdrop = BackdropPresentationSpec::default();

    // splitResize paints nothing by default (split-handle-polish ticket 01):
    // the press highlights the divider itself, so the band has no surface.
    assert!(
        backdrop.band_style(BackdropState::SplitResize).is_none(),
        "a Split Handle press must not outline the split's parent rect"
    );
    assert!(!backdrop.style(BackdropState::SplitResize).is_visible());

    // The maximized border is a resident band: the Underlay draws it in
    // the ring the real window leaves uncovered (ADR-0038 §6).
    assert!(
        backdrop.overlay_paint(BackdropState::Maximized).is_none(),
        "the Floating overlay no longer owns maximized"
    );
    let maximized = backdrop
        .band_style(BackdropState::Maximized)
        .expect("maximized is an Underlay band");
    assert_eq!(
        maximized.border_width,
        super::backdrop::BACKDROP_MAXIMIZED_BORDER_WIDTH
    );
    assert_eq!(
        maximized.border.map(|paint| paint.color),
        Some(BackdropColor::Semantic(PresentationColor::Accent))
    );
    assert_eq!(
        maximized.border.map(|paint| paint.alpha),
        Some(super::backdrop::BACKDROP_MAXIMIZED_BORDER_ALPHA)
    );
    assert_eq!(
        maximized.glow_radius,
        super::backdrop::BACKDROP_MAXIMIZED_GLOW_RADIUS
    );
    assert_eq!(
        maximized.glow_opacity,
        super::backdrop::BACKDROP_MAXIMIZED_GLOW_OPACITY
    );
    assert!(maximized.border_width >= 4.0);
    assert_eq!(
        maximized.glow(),
        Some((
            super::backdrop::BACKDROP_MAXIMIZED_GLOW_RADIUS,
            super::backdrop::BACKDROP_MAXIMIZED_GLOW_OPACITY
        ))
    );
    assert!(maximized.background.is_none());

    // Drag feedback belongs to the overlay, never to the band. Scheme A
    // (`window-drag-redesign` §2.3): the source is a 1pt hairline placeholder,
    // the hovered target a 2pt accent hairline over a veil, and a candidate
    // nobody hovers paints nothing at all.
    for (drag, width) in [
        (BackdropState::DragSource, 1.0),
        (BackdropState::DragTargetActive, 2.0),
    ] {
        assert!(backdrop.band_style(drag).is_none(), "{drag:?}");
        let overlay = backdrop
            .overlay_paint(drag)
            .unwrap_or_else(|| panic!("{drag:?} belongs to the overlay"));
        assert_eq!(overlay.border_width, width, "{drag:?}");
    }
    assert!(
        backdrop.overlay_paint(BackdropState::DragTarget).is_none(),
        "an unhovered candidate draws no outline"
    );

    // A configured drag background is the overlay's veil: it must sit above
    // the real windows, so the band never draws a drag state at all and the
    // same container rectangle is never painted by both presenters.
    let mut configured = backdrop;
    configured.drag_target.background = BackdropColor::Rgba(1, 2, 3, 255);
    assert!(
        configured.band_style(BackdropState::DragTarget).is_none(),
        "drag feedback belongs to the overlay as a whole"
    );
    let veil = configured
        .overlay_paint(BackdropState::DragTarget)
        .expect("a configured drag veil is an overlay paint");
    assert!(veil.background.is_some());
    assert_eq!(veil.border_width, 0.0, "no border, so no outline");
    assert!(veil.swap_badge.is_none(), "only the active target swaps");

    // No configured colours at all: neither presenter paints the state. Both
    // colours must go — the source and the active target carry a veil, which
    // would otherwise keep painting after the border is cleared.
    let mut unpainted = backdrop;
    for drag in [
        BackdropState::DragSource,
        BackdropState::DragTarget,
        BackdropState::DragTargetActive,
    ] {
        let style = match drag {
            BackdropState::DragSource => &mut unpainted.drag_source,
            BackdropState::DragTarget => &mut unpainted.drag_target,
            _ => &mut unpainted.drag_target_active,
        };
        style.background = BackdropColor::None;
        style.border = BackdropColor::None;
        style.border_width = 0.0;
    }
    for drag in [
        BackdropState::DragSource,
        BackdropState::DragTarget,
        BackdropState::DragTargetActive,
    ] {
        assert!(unpainted.band_style(drag).is_none(), "{drag:?}");
        assert!(unpainted.overlay_paint(drag).is_none(), "{drag:?}");
    }
}

#[test]
fn product_presentation_choices_are_explicit_engine_values() {
    let standin = StandInPresentationSpec::default();
    assert_eq!(standin.window_level, PresentationWindowLevel::Normal);
    assert!(standin.collection_behavior.transient);
    assert!(!standin.collection_behavior.can_join_all_spaces);
    assert!(!standin.collection_behavior.full_screen_auxiliary);
    assert_eq!(standin.corner_radius, 10.0);
    assert_eq!(standin.icon_side_fraction, 0.4);
    assert_eq!(standin.icon_max_side, 48.0);

    let backdrop = BackdropPresentationSpec::default();
    let split = backdrop.style(BackdropState::SplitResize);
    assert_eq!(split.window_level, PresentationWindowLevel::BelowNormal(1));
    // Both colours are `none` by default: the state is absent, so no pass
    // ever draws the accent band around a pressed seam.
    assert_eq!(split.background, BackdropColor::None);
    assert_eq!(split.border, BackdropColor::None);
    assert_eq!(split.border_width, 1.0);
    assert_eq!(
        backdrop
            .band_style(BackdropState::SplitResize)
            .and_then(|style| style.glow()),
        None
    );
    assert!(split.material.is_none());
    assert!(backdrop.collection_behavior.transient);
    assert!(!backdrop.collection_behavior.can_join_all_spaces);
    assert!(!backdrop.collection_behavior.full_screen_auxiliary);
    assert_eq!(
        backdrop.style(BackdropState::Maximized).window_level,
        PresentationWindowLevel::BelowNormal(1)
    );
    // Scheme A (`window-drag-redesign` §2.3): the source placeholder is a
    // faint white hairline, the hovered target an accent hairline over a dark
    // veil, and an unhovered candidate has no border at all.
    for (drag, color, width, alpha) in [
        (
            BackdropState::DragSource,
            PresentationColor::White,
            1.0,
            0.20,
        ),
        (
            BackdropState::DragTargetActive,
            PresentationColor::Accent,
            2.0,
            0.85,
        ),
    ] {
        let style = backdrop.style(drag);
        assert_eq!(style.border, BackdropColor::Semantic(color), "{drag:?}");
        assert_eq!(style.border_width, width, "{drag:?}");
        assert_eq!(style.border_alpha, alpha, "{drag:?}");
        assert!(
            backdrop.band_style(drag).is_none(),
            "the Floating overlay owns drag feedback: {drag:?}"
        );
    }
    assert_eq!(
        backdrop.style(BackdropState::SplitResize).background,
        BackdropColor::None
    );
}

#[test]
fn standin_traffic_lights_match_the_system_geometry_sheen_and_glyph_matrix() {
    let spec = StandInControlsPresentationSpec::default();
    assert_eq!(spec.button_diameter, 14.0, "system circles are 14pt");
    assert_eq!(spec.button_gap, 9.0, "9pt between neighbouring circles");
    assert_eq!(spec.leading_inset, 9.0, "first circle starts 9pt in");
    assert_eq!(spec.sheen_rim_width, 0.5, "the measured rim is 0.5pt");
    assert_eq!(spec.glyph_side, 6.0, "glyph side is the estimated 6pt");

    for sheen in [
        spec.inactive_sheen,
        spec.close_sheen,
        spec.minimize_sheen,
        spec.fullscreen_sheen,
    ] {
        assert_eq!(sheen.len(), 9, "nine measured stops");
        assert_eq!(sheen[0].location, 0.0, "starts at the circle top");
        assert_eq!(sheen[8].location, 1.0, "ends at the circle bottom");
        assert!(
            sheen
                .windows(2)
                .all(|pair| pair[0].location < pair[1].location),
            "stop locations must ascend from top to bottom"
        );
    }

    // Inactive: a bright rim (alpha > 0.95) at both poles, then a 20% -> 16%
    // translucent near-white fill through the middle.
    let inactive = spec.inactive_sheen;
    assert!(inactive[0].color.rgba8().3 >= 242, "top rim is ~95%");
    assert!(inactive[8].color.rgba8().3 >= 245, "bottom rim is ~96%");
    assert_eq!(inactive[2].color.rgba8(), (245, 245, 245, 51), "20% at 1pt");
    assert_eq!(
        inactive[5].color.rgba8(),
        (236, 236, 236, 42),
        "16.5% near the bottom"
    );
    assert!(
        inactive[6].color.rgba8().3 < inactive[2].color.rgba8().3,
        "the fill darkens downwards instead of staying flat"
    );

    // Focused cores are the measured #F55044 / #FCB200 / #00BC00 at 0.29.
    assert_eq!(spec.close_sheen[3].color.rgba8(), (0xF5, 0x50, 0x44, 0xFF));
    assert_eq!(
        spec.minimize_sheen[3].color.rgba8(),
        (0xFC, 0xB2, 0x00, 0xFF)
    );
    assert_eq!(
        spec.fullscreen_sheen[3].color.rgba8(),
        (0x00, 0xBC, 0x00, 0xFF)
    );
    assert!(
        spec.close_sheen[0].color != spec.close_sheen[3].color,
        "poles are brighter than the core"
    );

    for control in StandInControl::ALL {
        assert_eq!(
            spec.button_sheen(control, false, true, false),
            spec.inactive_sheen,
            "{control:?}: a merely hovered stand-in greys all three"
        );
        assert_eq!(
            spec.button_sheen(control, true, true, false),
            spec.focused_sheen(control),
            "{control:?}: focused draws its own measured gradient"
        );
        assert!(
            spec.button_sheen(control, true, false, false)
                .iter()
                .all(|stop| stop.color == spec.disabled_color),
            "{control:?}: a disabled control stays flat grey"
        );
    }

    let pressed = spec.button_sheen(StandInControl::Close, true, true, true);
    let factor = spec.button_pressed_darken_factor;
    for (darkened, base) in pressed.iter().zip(spec.close_sheen.iter()) {
        let (red, green, blue, alpha) = base.color.rgba8();
        assert_eq!(darkened.location, base.location);
        assert_eq!(
            darkened.color,
            PresentationColor::Rgba(
                (f64::from(red) * factor) as u8,
                (f64::from(green) * factor) as u8,
                (f64::from(blue) * factor) as u8,
                alpha,
            )
        );
    }

    assert_eq!(
        spec.glyph_color(StandInControl::Close, true, true),
        spec.close_glyph_color
    );
    assert_eq!(
        spec.glyph_color(StandInControl::Minimize, true, true),
        spec.minimize_glyph_color
    );
    assert_eq!(
        spec.glyph_color(StandInControl::Fullscreen, true, true),
        spec.fullscreen_glyph_color
    );
    assert_eq!(
        spec.glyph_color(StandInControl::Close, true, false),
        spec.inactive_glyph_color,
        "an inactive light draws the mid grey glyph"
    );
    assert_eq!(
        spec.glyph_color(StandInControl::Close, false, true),
        spec.inactive_glyph_color,
        "a disabled control draws the mid grey glyph"
    );
}

#[test]
fn one_hovered_control_reveals_all_three_glyphs() {
    let controls = StandInControl::ALL
        .iter()
        .map(|control| StandInControlState {
            control: *control,
            enabled: true,
        })
        .collect::<Vec<_>>();
    for hovered in [
        None,
        Some(StandInControl::Close),
        Some(StandInControl::Minimize),
        Some(StandInControl::Fullscreen),
    ] {
        let presentation = StandInControlsPresentation {
            controls: controls.clone(),
            hovered,
            pressed: None,
            focused: false,
        };
        assert_eq!(
            presentation.glyphs_visible(),
            hovered.is_some(),
            "hovered={hovered:?}: one group judgement drives all three glyphs"
        );
    }
}

#[test]
fn resident_chrome_tokens_match_the_scheme_one_visual_spec() {
    let spec = StandInResidentChromeSpec::default();
    assert_eq!(spec.dim_veil_color, PresentationColor::Rgba(18, 20, 24, 41));
    assert_eq!(spec.badge_label, "Preview");
    assert_eq!(spec.badge_inset, 8.0);
    assert_eq!(
        spec.badge_bg_color,
        PresentationColor::Rgba(24, 26, 30, 184)
    );
    assert_eq!(
        spec.badge_border_color,
        PresentationColor::Rgba(255, 255, 255, 64)
    );
    assert_eq!(
        spec.badge_text_color,
        PresentationColor::Rgba(255, 255, 255, 224)
    );
    assert_eq!(spec.badge_min_standin_width, 120.0);
    assert_eq!(spec.badge_min_standin_height, 60.0);
}

#[test]
fn resident_chrome_layout_places_the_badge_top_right() {
    let spec = StandInResidentChromeSpec::default();
    let standin = Rect::new(0.0, 0.0, 400.0, 300.0);
    let layout = standin_resident_chrome_layout(standin, &spec);
    let badge = layout
        .badge_frame
        .expect("a full-size stand-in shows the badge");
    assert_eq!(
        badge,
        Rect::new(
            400.0 - 8.0 - spec.badge_size.width,
            8.0,
            spec.badge_size.width,
            spec.badge_size.height
        )
    );
    assert_eq!(layout.badge_corner_radius, spec.badge_size.height / 2.0);
}

#[test]
fn resident_chrome_hides_the_badge_below_the_minimum_size() {
    let spec = StandInResidentChromeSpec::default();
    for standin in [
        Rect::new(0.0, 0.0, 119.0, 80.0),
        Rect::new(0.0, 0.0, 200.0, 59.0),
    ] {
        let layout = standin_resident_chrome_layout(standin, &spec);
        assert_eq!(layout.badge_frame, None, "{standin:?}");
    }
    let boundary = standin_resident_chrome_layout(Rect::new(0.0, 0.0, 120.0, 60.0), &spec);
    assert!(boundary.badge_frame.is_some());
}

#[test]
fn the_focused_border_is_a_quiet_resident_underlay_hairline() {
    let backdrop = BackdropPresentationSpec::default();
    let focused = backdrop.style(BackdropState::Focused);
    assert_eq!(
        focused.border,
        BackdropColor::Semantic(PresentationColor::White)
    );
    assert_eq!(focused.border_alpha, 0.65);
    assert_eq!(focused.border_width, 2.0);
    assert_eq!(
        focused.background,
        BackdropColor::Semantic(PresentationColor::White)
    );
    assert_eq!(focused.background_alpha, 0.06);
    assert_eq!(
        focused.window_level,
        PresentationWindowLevel::BelowNormal(1)
    );
    assert!(focused.material.is_none());
    let band = backdrop
        .band_style(BackdropState::Focused)
        .expect("the focused border lives on the Underlay band");
    assert_eq!(band.glow(), None, "the focused border has no glow");
    assert_eq!(backdrop.overlay_paint(BackdropState::Focused), None);
    assert_eq!(
        super::backdrop::BACKDROP_FOCUSED_TRANSITION_DURATION_MS,
        200
    );
    let maximized = backdrop.style(BackdropState::Maximized);
    assert_eq!(maximized.border_width, 4.0);
    assert_eq!(
        maximized.border,
        BackdropColor::Semantic(PresentationColor::Accent)
    );
    assert!(
        backdrop
            .surface_style(BackdropState::Maximized)
            .glow()
            .is_some()
    );
}

#[test]
fn defaults_hold_the_documented_beats() {
    let spec = ToastPresentationSpec::default();
    assert_eq!(spec.duration_ms, 800, "the dwell is 800ms");
    assert_eq!(spec.fade_ms, TOAST_FADE_DURATION_MS, "the fade is 260ms");
    assert_eq!(spec.top_inset, TOAST_TOP_INSET);
    assert_eq!(spec.font_size_ratio, TOAST_FONT_SIZE_RATIO);
    assert_eq!(
        spec.lifetime_seconds(),
        1.24,
        "180ms slide-in + 800ms dwell + 260ms fade"
    );
    assert_eq!(
        spec.hold_fraction(),
        980.0 / 1240.0,
        "the plate is opaque from the landing through the dwell"
    );
}

#[test]
fn the_default_plate_is_a_rounded_shadowed_block() {
    let spec = ToastPresentationSpec::default();
    assert_eq!(spec.corner_radius, TOAST_CORNER_RADIUS);
    assert_eq!(spec.padding_x, TOAST_PADDING_X);
    assert_eq!(spec.padding_y, TOAST_PADDING_Y);
    assert_eq!(spec.background_alpha, TOAST_BACKGROUND_ALPHA);
    assert_eq!(spec.background, BackdropColor::Rgba(0, 0, 0, 0xFF));
    assert_eq!(
        spec.color,
        BackdropColor::Semantic(PresentationColor::White)
    );
    assert!(
        spec.shadow.enabled,
        "the ticket asks for the shadow to be on by default"
    );
    assert_eq!(spec.shadow.opacity, TOAST_SHADOW_OPACITY);
    assert_eq!(spec.shadow.radius, TOAST_SHADOW_RADIUS);
    assert_eq!(spec.shadow.offset_y, TOAST_SHADOW_OFFSET_Y);
    assert_eq!(
        spec.stroke.width, TOAST_STROKE_WIDTH_OFF,
        "the stroke is off unless the user turns it on"
    );
    assert_eq!(spec.stroke.color, TOAST_STROKE_COLOR);
}

#[test]
fn the_slide_comes_from_a_fraction_of_the_plate_height() {
    let spec = ToastPresentationSpec::default();
    assert_eq!(spec.appear_seconds(), 0.18, "the slide-in is 180ms");
    assert!((spec.appear_fraction() - 180.0 / 1240.0).abs() < 1e-12);
    assert_eq!(spec.slide_distance(100.0), 60.0);
    assert_eq!(spec.slide_distance(0.0), 0.0);
    assert_eq!(
        spec.slide_distance(-5.0),
        0.0,
        "a degenerate frame must not invent travel"
    );
}

#[test]
fn a_zero_length_config_has_no_lifetime_to_animate() {
    let spec = ToastPresentationSpec {
        duration_ms: 0,
        fade_ms: 0,
        ..ToastPresentationSpec::default()
    };
    assert_eq!(spec.lifetime_seconds(), 0.0);
    assert_eq!(spec.appear_fraction(), 0.0);
    assert_eq!(spec.hold_fraction(), 0.0);
}

#[test]
fn a_disabled_config_draws_nothing() {
    let config = ToastConfig {
        enabled: false,
        ..ToastConfig::default()
    };
    assert_eq!(ToastPresentationSpec::from_config(&config), None);
}

#[test]
fn an_enabled_config_keeps_the_configured_duration_only() {
    let config = ToastConfig {
        duration_ms: 250,
        ..ToastConfig::default()
    };
    let spec = ToastPresentationSpec::from_config(&config).expect("enabled draws");
    assert_eq!(spec.duration_ms, 250);
    assert_eq!(spec.top_inset, TOAST_TOP_INSET);
    assert_eq!(spec.font_size_ratio, TOAST_FONT_SIZE_RATIO);
}

#[test]
fn an_enabled_config_carries_the_shadow_switch_and_the_stroke() {
    let config = ToastConfig {
        shadow: false,
        stroke: slat_platform_api::legacy::ToastStrokeConfig {
            color: BackdropColor::Semantic(PresentationColor::Accent),
            width: 2.0,
        },
        ..ToastConfig::default()
    };
    let spec = ToastPresentationSpec::from_config(&config).expect("enabled draws");
    assert!(
        !spec.shadow.enabled,
        "`shadow = false` turns the shadow off"
    );
    assert_eq!(
        spec.stroke.width, 2.0,
        "the configured width reaches the spec"
    );
    assert_eq!(
        spec.stroke.color,
        BackdropColor::Semantic(PresentationColor::Accent)
    );
}

#[test]
fn the_font_grows_with_the_visible_frame_height() {
    let spec = ToastPresentationSpec::default();
    let hd = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let uhd = Rect::new(0.0, 0.0, 3008.0, 1692.0);
    assert_eq!(spec.font_size(hd), 1080.0 * 0.04);
    assert_eq!(spec.font_size(uhd), 1692.0 * 0.04);
    assert!(
        spec.font_size(uhd) > spec.font_size(hd),
        "a taller frame must read bigger, not identical"
    );
    assert_eq!(spec.font_size(Rect::new(0.0, 0.0, 640.0, 400.0)), 24.0);
}

#[test]
fn the_box_is_top_centred_below_the_visible_frame_top_edge() {
    let spec = ToastPresentationSpec {
        position: slat_platform_api::legacy::ToastPosition::TopCenter,
        ..ToastPresentationSpec::default()
    };
    let visible = Rect::new(100.0, 50.0, 1000.0, 800.0);
    let rect = spec.toast_rect(visible);
    assert_eq!(rect.origin.x, 100.0 + (1000.0 - rect.size.width) / 2.0);
    assert_eq!(rect.origin.y, 50.0 + TOAST_TOP_INSET);
    assert_eq!(rect.size.width, TOAST_MIN_WIDTH);
    assert_eq!(rect.size.height, TOAST_SINGLE_LINE_HEIGHT);

    let centered = ToastPresentationSpec::default().toast_rect(visible);
    assert_eq!(
        centered.origin.y,
        50.0 + (800.0 - TOAST_SINGLE_LINE_HEIGHT) / 2.0
    );
}

#[test]
fn positions_levels_and_caller_duration_resolve_cleanly() {
    let visible = Rect::new(0.0, 38.0, 1440.0, 862.0);
    let text = ToastText::warning("TILING PAUSED")
        .with_detail("Stage Manager")
        .with_duration_ms(4500);
    let spec = ToastPresentationSpec {
        position: slat_platform_api::legacy::ToastPosition::BottomRight,
        ..ToastPresentationSpec::default()
    };
    assert_eq!(spec.effective_duration_ms(&text), 4500);
    let default_warn = ToastText::warning("Heads up");
    assert_eq!(spec.effective_duration_ms(&default_warn), 2200);
    let default_err = ToastText::error("Failed");
    assert_eq!(spec.effective_duration_ms(&default_err), 3000);
    let size = spec.card_size(&text);
    assert_eq!(size.height, TOAST_TWO_LINE_HEIGHT);
    let bottom_right = spec.toast_rect_for(visible, size, 0.0);
    assert_eq!(
        bottom_right.origin.x,
        visible.origin.x + visible.size.width - TOAST_EDGE_INSET - size.width
    );
    assert_eq!(
        bottom_right.origin.y,
        visible.origin.y + visible.size.height - TOAST_EDGE_INSET - size.height
    );
    let stacked = spec.toast_rect_for(visible, size, spec.stack_offset_for(1));
    assert_eq!(
        stacked.origin.y, bottom_right.origin.y,
        "stacked toast sits at the exact same anchor with zero offset"
    );
}

#[test]
fn the_toast_window_is_a_transient_full_screen_auxiliary_all_spaces_panel() {
    let window = ToastWindowPresentationSpec::default();
    assert_eq!(window.window_level, PresentationWindowLevel::Status);
    assert!(
        window.collection_behavior.transient,
        "hides in Mission Control"
    );
    assert!(
        window.collection_behavior.ignores_cycle,
        "never enters Cmd+` cycling"
    );
    assert!(
        window.collection_behavior.can_join_all_spaces,
        "one window serves every Space"
    );
    assert!(
        window.collection_behavior.full_screen_auxiliary,
        "shows over another app's native full screen"
    );
    assert!(
        window.ignores_mouse_events,
        "a hint must never swallow a click"
    );
}
