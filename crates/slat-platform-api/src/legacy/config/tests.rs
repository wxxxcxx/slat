use super::{
    DEFAULT_RATIO_PRESETS, LAYOUT_TRANSITION_DURATION_DEFAULT_MS,
    LAYOUT_TRANSITION_DURATION_MAX_MS, LayoutConfig, LayoutPadding, SPACE_STRETCH_DURATION_MAX_MS,
    SPACE_SWITCH_ANIMATION_DEFAULT, SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
    STANDIN_FADE_OUT_DURATION_DEFAULT_MS, STANDIN_FADE_OUT_DURATION_MAX_MS, SpaceSwitchAnimation,
};

#[test]
fn the_maximize_ring_takes_the_widest_space_padding_side() {
    let uniform = LayoutPadding::default();
    assert_eq!(uniform.largest_inset(), 6.0);
    let asymmetric = LayoutPadding {
        top: 4.0,
        bottom: 10.0,
        left: 2.0,
        right: 8.0,
    };
    assert_eq!(
        asymmetric.largest_inset(),
        10.0,
        "an asymmetric padding still yields one ring width"
    );
    assert_eq!(
        LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        }
        .largest_inset(),
        0.0
    );
    assert_eq!(
        asymmetric.inset(crate::legacy::Rect::new(100.0, 200.0, 1000.0, 800.0)),
        crate::legacy::Rect::new(102.0, 204.0, 990.0, 786.0),
        "per-side padding insets each edge independently"
    );
}

#[test]
fn window_frame_animation_defaults_to_on() {
    assert!(LayoutConfig::default().window_frame_animation);
}

#[test]
fn layout_transition_defaults_do_not_drift() {
    assert_eq!(LAYOUT_TRANSITION_DURATION_DEFAULT_MS, 700);
    assert_eq!(LAYOUT_TRANSITION_DURATION_MAX_MS, 1000);
    let config = LayoutConfig::default();
    assert!(config.layout_transition_animation);
    assert_eq!(config.layout_transition_duration_ms, 700);
}

#[test]
fn space_switch_animation_modes_round_trip_their_config_strings() {
    for (mode, text) in [
        (SpaceSwitchAnimation::System, "system"),
        (SpaceSwitchAnimation::Stretch, "stretch"),
        (SpaceSwitchAnimation::Instant, "instant"),
    ] {
        assert_eq!(mode.as_str(), text);
        assert_eq!(SpaceSwitchAnimation::parse(text), Some(mode));
    }
    assert_eq!(SpaceSwitchAnimation::parse("System"), None);
    assert_eq!(SpaceSwitchAnimation::parse("animated"), None);
}

#[test]
fn space_switch_animation_defaults_and_range_do_not_drift() {
    assert_eq!(SPACE_SWITCH_ANIMATION_DEFAULT, SpaceSwitchAnimation::System);
    assert_eq!(SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS, 250);
    assert_eq!(SPACE_STRETCH_DURATION_MAX_MS, 1000);
    let config = LayoutConfig::default();
    assert_eq!(
        config.space_switch_animation,
        SPACE_SWITCH_ANIMATION_DEFAULT
    );
    assert_eq!(
        config.space_stretch_duration_ms,
        SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS
    );
}

#[test]
fn standin_fade_out_defaults_and_range_do_not_drift() {
    assert_eq!(STANDIN_FADE_OUT_DURATION_DEFAULT_MS, 500);
    assert_eq!(STANDIN_FADE_OUT_DURATION_MAX_MS, 2000);
    assert_eq!(
        LayoutConfig::default().standin_fade_out_duration_ms,
        STANDIN_FADE_OUT_DURATION_DEFAULT_MS
    );
}

#[test]
fn layout_defaults_do_not_drift_while_config_is_reworked() {
    let config = LayoutConfig::default();
    assert_eq!(config.container_padding, 6.0);
    assert_eq!(config.loop_hz, 60);
    assert_eq!(config.floating_move_step, 24.0);
    assert_eq!(config.snapshot_refresh_interval_ms, 500);
    assert_eq!(config.window_corner_radius, 10.0);
    assert_eq!(
        config.min_container_size,
        crate::legacy::Size::new(80.0, 80.0)
    );
    assert_eq!(config.ratio_presets, DEFAULT_RATIO_PRESETS.to_vec());
    assert_eq!(config.ratio_step, 0.05);
    assert!(config.key_bindings.is_empty());
}
