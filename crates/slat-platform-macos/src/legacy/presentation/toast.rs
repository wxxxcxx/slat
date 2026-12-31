//! The Toast: one transient line of large text on the Interaction Overlay.
//!
//! A Toast describes what the user just did (`3 / 4` after a Space switch).
//! It draws for [`ToastPresentationSpec::duration_ms`], slides in and out, and
//! removes itself, so the panel is back to zero visible layers once the last
//! Toast is gone (ADR-0038 §2). It never joins the input shape: a hint must not
//! swallow a click.
//!
//! The look is engine-owned like every other presentation value: the platform
//! maps [`BackdropColor`] to an AppKit colour and the spec's numbers to a plate
//! layer; it never invents a font size, an inset, a radius or a duration of its
//! own. [`ToastText`] is the text contract: the daemon produces it through pure
//! constructors, the platform only renders the lines.

mod spec;
mod text;

pub use spec::{
    TOAST_APPEAR_DURATION_MS, TOAST_BACKGROUND_ALPHA, TOAST_CORNER_RADIUS, TOAST_DETAIL_FONT_SIZE,
    TOAST_EDGE_INSET, TOAST_FADE_DURATION_MS, TOAST_FONT_SIZE_RATIO, TOAST_ICON_BADGE_SIZE,
    TOAST_ICON_TEXT_GAP, TOAST_LINE_HEIGHT_RATIO, TOAST_MAX_STACK, TOAST_MAX_WIDTH,
    TOAST_MIN_FONT_SIZE, TOAST_MIN_WIDTH, TOAST_PADDING_X, TOAST_PADDING_Y, TOAST_SHADOW_COLOR,
    TOAST_SHADOW_OFFSET_Y, TOAST_SHADOW_OPACITY, TOAST_SHADOW_RADIUS, TOAST_SINGLE_LINE_HEIGHT,
    TOAST_SLIDE_DISTANCE_RATIO, TOAST_SLIDE_TRAVEL, TOAST_STACK_GAP, TOAST_STROKE_COLOR,
    TOAST_STROKE_WIDTH_OFF, TOAST_TITLE_FONT_SIZE, TOAST_TOP_INSET, TOAST_TWO_LINE_HEIGHT,
    TOAST_WIDTH_RATIO, ToastEasing, ToastPresentationSpec, ToastShadowSpec, ToastStrokeSpec,
    ToastWindowPresentationSpec,
};
pub use text::{
    TOAST_FLOATING, TOAST_MAXIMIZE_OFF, TOAST_MAXIMIZE_ON, TOAST_REASON_STAGE_MANAGER,
    TOAST_SHARE_DECIMALS, TOAST_TILING, TOAST_TILING_OFF, TOAST_TILING_ON, TOAST_TILING_PAUSED,
    ToastLevel, ToastText,
};

#[cfg(test)]
mod tests {
    use super::super::backdrop::BackdropColor;
    use super::super::primitives::{PresentationColor, PresentationWindowLevel};
    use super::*;
    use crate::legacy::{Rect, ToastConfig};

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
            stroke: crate::legacy::ToastStrokeConfig {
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
            position: crate::legacy::ToastPosition::TopCenter,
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
            position: crate::legacy::ToastPosition::BottomRight,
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
    fn the_space_scene_names_the_strip_position_and_length() {
        assert_eq!(
            ToastText::space(3, 4),
            Some(ToastText::new("Space 3 / 4")),
            "the Space label, ordinal and total are the whole hint"
        );
        assert_eq!(
            ToastText::space(1, 1),
            None,
            "one Space is not worth a hint"
        );
        assert_eq!(ToastText::space(0, 4), None, "zero is not an ordinal");
        assert_eq!(ToastText::space(5, 4), None, "past the total is not a fact");
    }

    #[test]
    fn a_secondary_line_joins_below_the_primary_one() {
        let text = ToastText::with_secondary("TILING PAUSED", "Stage Manager");
        assert_eq!(text.layer_string(), "TILING PAUSED\nStage Manager");
        assert_eq!(ToastText::new("FLOATING").layer_string(), "FLOATING");
    }

    #[test]
    fn the_tiling_scene_reports_which_way_the_switch_went() {
        assert_eq!(ToastText::tiling(true), ToastText::new(TOAST_TILING_ON));
        assert_eq!(ToastText::tiling(false), ToastText::new(TOAST_TILING_OFF));
    }

    #[test]
    fn the_maximize_scene_reports_which_way_the_mode_went() {
        assert_eq!(ToastText::maximize(true), ToastText::new(TOAST_MAXIMIZE_ON));
        assert_eq!(
            ToastText::maximize(false),
            ToastText::new(TOAST_MAXIMIZE_OFF)
        );
    }

    #[test]
    fn the_pause_scene_pairs_the_headline_with_its_reason() {
        let text = ToastText::pause(crate::legacy::PauseReason::StageManager);
        assert_eq!(text.primary, TOAST_TILING_PAUSED);
        assert_eq!(text.secondary.as_deref(), Some(TOAST_REASON_STAGE_MANAGER));
    }

    #[test]
    fn the_layer_scene_names_the_layer_the_window_now_has() {
        assert_eq!(
            ToastText::window_layer(crate::legacy::WindowClass::Floating),
            Some(ToastText::new(TOAST_FLOATING))
        );
        assert_eq!(
            ToastText::window_layer(crate::legacy::WindowClass::Tiled),
            Some(ToastText::new(TOAST_TILING))
        );
        assert_eq!(
            ToastText::window_layer(crate::legacy::WindowClass::Ignored),
            None,
            "an ignored window never changed layer"
        );
    }

    #[test]
    fn the_ratio_scene_formats_the_share_without_trailing_zeros() {
        assert_eq!(
            ToastText::layout_share(0.618),
            Some(ToastText::new("0.618")),
            "the preset is the whole hint"
        );
        assert_eq!(ToastText::layout_share(0.5), Some(ToastText::new("0.5")));
        assert_eq!(
            ToastText::layout_share(1.0 / 3.0),
            Some(ToastText::new("0.333")),
            "a repeating preset rounds instead of printing its tail"
        );
        assert_eq!(ToastText::layout_share(0.2), Some(ToastText::new("0.2")));
    }

    #[test]
    fn the_ratio_scene_refuses_a_value_no_split_can_have() {
        assert_eq!(ToastText::layout_share(0.0), None);
        assert_eq!(ToastText::layout_share(1.0), None);
        assert_eq!(ToastText::layout_share(f64::NAN), None);
        assert_eq!(ToastText::layout_share(-0.5), None);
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

    #[test]
    fn the_display_scene_is_silent_on_a_single_display_desktop() {
        assert_eq!(
            ToastText::display_name("Studio Display", 2),
            Some(ToastText::new("Studio Display"))
        );
        assert_eq!(
            ToastText::display_name("Studio Display", 1),
            None,
            "one display needs no name: there is nowhere else to land"
        );
        assert_eq!(ToastText::display_name("", 2), None, "no name, no hint");
        assert_eq!(
            ToastText::display_name("  Studio Display  ", 2),
            Some(ToastText::new("Studio Display")),
            "the system name is copied trimmed, never padded"
        );
    }
}
