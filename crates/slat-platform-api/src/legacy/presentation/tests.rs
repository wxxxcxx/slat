use super::frame_animation::{
    FrameAnimationSpec, frame_write_axes, frame_write_budget, frame_write_operations,
    landing_write_axes,
};
use super::interaction::{
    InteractionPresentationSpec, SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY,
    SlotDragHandlePresentationSpec,
};
use crate::legacy::WriteAxes;
use crate::{
    TOAST_FLOATING, TOAST_MAXIMIZE_OFF, TOAST_MAXIMIZE_ON, TOAST_REASON_STAGE_MANAGER,
    TOAST_TILING, TOAST_TILING_OFF, TOAST_TILING_ON, TOAST_TILING_PAUSED, ToastText,
};
use slat_core::PresentationColor;
use slat_core::Rect;
use slat_core::{
    LAYOUT_TRANSITION_DURATION_DEFAULT_MS, LAYOUT_TRANSITION_DURATION_MAX_MS, LayoutConfig,
};
use std::time::Duration;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

#[test]
fn the_default_spec_is_the_documented_timeline() {
    let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
    assert_eq!(spec.duration, Duration::from_millis(700));
    assert_eq!(
        spec,
        FrameAnimationSpec::from_layout_config(&LayoutConfig::default())
            .unwrap_or(FrameAnimationSpec::DISABLED)
    );
    assert_eq!(spec.min_hz, 30);
    assert_eq!(spec.max_hz, 120);
    assert_eq!(spec.max_writes_per_frame, 2);
    assert_eq!(spec.verify_attempts, 2);
}

#[test]
fn the_spec_duration_comes_from_the_layout_config() {
    let configured = LayoutConfig {
        layout_transition_duration_ms: 350,
        ..LayoutConfig::default()
    };
    let spec = FrameAnimationSpec::from_layout_config(&configured)
        .expect("an enabled transition resolves to a spec");
    assert_eq!(spec.duration, Duration::from_millis(350));
    assert_eq!(spec.min_hz, FrameAnimationSpec::LAYOUT_TRANSITION.min_hz);

    let zero_duration = LayoutConfig {
        layout_transition_duration_ms: 0,
        ..LayoutConfig::default()
    };
    assert!(FrameAnimationSpec::from_layout_config(&zero_duration).is_none());

    let switched_off = LayoutConfig {
        layout_transition_animation: false,
        // Even a non-zero duration animates nothing when the switch is off.
        layout_transition_duration_ms: LAYOUT_TRANSITION_DURATION_DEFAULT_MS,
        ..LayoutConfig::default()
    };
    assert!(FrameAnimationSpec::from_layout_config(&switched_off).is_none());

    let maximum = LayoutConfig {
        layout_transition_duration_ms: LAYOUT_TRANSITION_DURATION_MAX_MS,
        ..LayoutConfig::default()
    };
    assert_eq!(
        FrameAnimationSpec::from_layout_config(&maximum).map(|spec| spec.duration),
        Some(Duration::from_millis(u64::from(
            LAYOUT_TRANSITION_DURATION_MAX_MS
        )))
    );
}

#[test]
fn spec_frames_advance_monotonically_and_land_on_the_target() {
    let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(500.0, 0.0, 100.0, 100.0);
    let mut previous = from.origin.x;
    for tick in 0..20 {
        let elapsed = Duration::from_millis(tick * 12);
        let frame = spec.frame(from, to, elapsed);
        assert!(frame.origin.x >= previous);
        previous = frame.origin.x;
    }
    assert_eq!(spec.frame(from, to, spec.duration), to);
    assert!(spec.finished(spec.duration));
}

#[test]
fn frame_axes_are_classified_per_axis() {
    let from = rect(100.0, 100.0, 200.0, 150.0);
    assert_eq!(
        frame_write_axes(from, rect(140.0, 100.0, 200.0, 150.0)),
        Some(WriteAxes::PositionOnly)
    );
    assert_eq!(
        frame_write_axes(from, rect(100.0, 100.0, 260.0, 150.0)),
        Some(WriteAxes::SizeOnly)
    );
    assert_eq!(
        frame_write_axes(from, rect(140.0, 130.0, 260.0, 180.0)),
        Some(WriteAxes::Full)
    );
    assert_eq!(frame_write_axes(from, from), None);
    // Within tolerance is not a change.
    assert_eq!(
        frame_write_axes(from, rect(100.5, 100.5, 200.5, 150.5)),
        None
    );
}

#[test]
fn frame_budget_staggers_when_the_previous_frame_overran() {
    let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
    let interval = spec.interval(60);
    assert_eq!(frame_write_budget(&spec, None, 60), 2);
    assert_eq!(frame_write_budget(&spec, Some(interval / 2), 60), 2);
    assert_eq!(frame_write_budget(&spec, Some(interval * 2), 60), 1);
}

#[test]
fn the_landing_write_is_pixel_exact() {
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let target = rect(400.0, 300.0, 600.0, 450.0);
    // A frame that is inside the mid-flight tolerances still lands exactly.
    let almost = rect(399.5, 300.0, 600.0, 450.0);
    assert_eq!(
        landing_write_axes(almost, target),
        Some(WriteAxes::PositionOnly)
    );
    assert_eq!(landing_write_axes(from, target), Some(WriteAxes::Full));
    assert_eq!(landing_write_axes(target, target), None);
}

#[test]
fn the_budget_counts_platform_writes() {
    assert_eq!(frame_write_operations(WriteAxes::PositionOnly), 1);
    assert_eq!(frame_write_operations(WriteAxes::SizeOnly), 1);
    assert_eq!(frame_write_operations(WriteAxes::Full), 3);
    let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
    assert_eq!(spec.max_writes_per_frame, 2);
}

#[test]
fn slot_drag_handle_grip_constants_match_the_pill_table() {
    let spec = SlotDragHandlePresentationSpec::default();
    assert_eq!(spec.dot_count, (3, 2));
    assert_eq!(spec.dot_diameter, 2.0);
    assert_eq!(spec.dot_spacing, 3.0);
    assert_eq!(spec.grip_padding, 3.0);
    assert_eq!(spec.hit_size, (48.0, 14.0));
    assert_eq!(spec.corner_radius, 7.0);
    // The plate: `rgba(24, 26, 30, 0.72)` under a `rgba(255, 255, 255, 0.25)`
    // hairline.
    assert_eq!(spec.plate_fill, PresentationColor::Rgba(24, 26, 30, 184));
    assert_eq!(spec.plate_border, PresentationColor::White.with_alpha(0.25));
    assert_eq!(spec.plate_border_width, 0.5);
    // A full capsule: the radius is half the plate's height.
    assert_eq!(spec.corner_radius * 2.0, spec.hit_size.1);
    assert_eq!(spec.rest_color, PresentationColor::White);
    assert_eq!(spec.rest_alpha, 0.55);
    assert_eq!(spec.hover_color, PresentationColor::White);
    assert_eq!(spec.hover_alpha, 0.90);
    assert_eq!(spec.pressed_color, PresentationColor::Accent);
    assert_eq!(spec.pressed_alpha, 1.0);

    // `.scratch/slot-drag-handle-top-center/spec.md`: the pointer reveals the
    // handle on the event that puts it on the bar, and the hide still trails by
    // 150ms so a quick exit-and-return does not flicker.
    assert_eq!(SLOT_DRAG_HANDLE_ENTER_DELAY, std::time::Duration::ZERO);
    assert_eq!(
        SLOT_DRAG_HANDLE_EXIT_DELAY,
        std::time::Duration::from_millis(150)
    );

    // The dot grid must fit inside the plate with its padding on both axes,
    // or the capsule mask would clip a dot. Two rows of 2pt dots 3pt apart
    // occupy 5pt of the 14pt plate, leaving 4.5pt per side.
    let (columns, rows) = spec.dot_count;
    let extent = |count| (count - 1) as f64 * spec.dot_spacing + spec.dot_diameter;
    assert!(extent(columns) + 2.0 * spec.grip_padding <= spec.hit_size.0);
    assert!(extent(rows) + 2.0 * spec.grip_padding <= spec.hit_size.1);
}

#[test]
fn interaction_overlay_stays_single_space_and_above_outlines() {
    let interaction = InteractionPresentationSpec::default();
    assert_eq!(interaction.handle_layer_z, 1.0);
    assert_eq!(interaction.decoration_layer_z, 0.0);
    assert_eq!(interaction.slot_drag_handle.hit_size, (48.0, 14.0));
    assert_eq!(interaction.split_divider.min_hot_thickness, 8.0);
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
