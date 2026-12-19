use super::{
    BackdropColor, BackdropPresentationSpec, BackdropState, InteractionPresentationSpec,
    PresentationColor, PresentationWindowLevel, SLOT_DRAG_HANDLE_ENTER_DELAY,
    SLOT_DRAG_HANDLE_EXIT_DELAY, SlotDragHandlePresentationSpec, StandInControlsPresentationSpec,
    StandInPresentationSpec, StandInResidentChromeSpec, standin_resident_chrome_layout,
};
use crate::{StandInControl, StandInControlState, StandInControlsPresentation};

#[test]
fn configured_backdrop_colors_replace_only_the_configured_state() {
    let config = crate::config::BackdropConfig {
        enabled: true,
        drag_source: crate::config::BackdropStateConfig {
            background: BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44),
            border: BackdropColor::Semantic(PresentationColor::Accent),
        },
        ..crate::config::BackdropConfig::default()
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

    let disabled = BackdropPresentationSpec::from_config(&crate::config::BackdropConfig {
        enabled: false,
        ..crate::config::BackdropConfig::default()
    });
    for state in BackdropState::ALL {
        assert!(!disabled.style(state).is_visible(), "{state:?}");
    }
}

#[test]
fn split_handle_windows_stay_out_of_the_application_window_cycle() {
    // space-handles/spec.md and issues/01: Split Handle panels are
    // transient, single-Space and must not enter Cmd+` cycling or become a
    // focus choice.
    let interaction = InteractionPresentationSpec::default();
    assert!(interaction.collection_behavior.transient);
    assert!(interaction.collection_behavior.ignores_cycle);
    assert!(!interaction.collection_behavior.can_join_all_spaces);
    assert!(
        !interaction.collection_behavior.full_screen_auxiliary,
        "the Overlay is per-Space: it must not cover another app's full screen"
    );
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
        super::BACKDROP_MAXIMIZED_BORDER_WIDTH
    );
    assert_eq!(
        maximized.border.map(|paint| paint.color),
        Some(BackdropColor::Semantic(PresentationColor::Accent))
    );
    assert_eq!(
        maximized.border.map(|paint| paint.alpha),
        Some(super::BACKDROP_MAXIMIZED_BORDER_ALPHA)
    );
    assert_eq!(maximized.glow_radius, super::BACKDROP_MAXIMIZED_GLOW_RADIUS);
    assert_eq!(
        maximized.glow_opacity,
        super::BACKDROP_MAXIMIZED_GLOW_OPACITY
    );
    assert!(maximized.border_width >= 4.0);
    assert_eq!(
        maximized.glow(),
        Some((
            super::BACKDROP_MAXIMIZED_GLOW_RADIUS,
            super::BACKDROP_MAXIMIZED_GLOW_OPACITY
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

    let interaction = InteractionPresentationSpec::default();
    assert_eq!(
        interaction.handle_window_level,
        PresentationWindowLevel::Floating
    );
    assert!(!interaction.collection_behavior.can_join_all_spaces);
    assert_eq!(interaction.handle_layer_z, 1.0);
    assert_eq!(interaction.decoration_layer_z, 0.0);
}

/// `.scratch/window-drag-redesign/spec.md` §2.1: the handle is a floating
/// pill centred on the Slot's top edge — a 48×14 dark translucent plate with
/// a hairline light border holding a 3-column × 2-row grid of fine dots. The
/// retired 36×10 invisible hit bar painted dots and nothing else.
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

// ---- Frame Animation (ADR-0046) -------------------------------------------

use super::{
    FrameAnimationSpec, ease_out_cubic, frame_hz_after, frame_rate_ceiling_hz, frame_write_axes,
    frame_write_budget, frame_write_operations, interpolate_frame, landing_write_axes,
};
use crate::{
    LAYOUT_TRANSITION_DURATION_DEFAULT_MS, LAYOUT_TRANSITION_DURATION_MAX_MS, LayoutConfig, Rect,
    WriteAxes,
};
use std::time::Duration;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

/// The default spec is the configured 700 ms timeline inside 30–120 Hz.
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

/// The configured duration is the timeline's duration; a zero duration and a
/// disabled switch resolve to the same "no animation" answer.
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

/// Interpolation starts at the source frame, ends exactly at the target, and
/// clamps outside the timeline.
#[test]
fn interpolation_starts_and_ends_on_the_endpoints() {
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    assert_eq!(interpolate_frame(from, to, 0.0), from);
    assert_eq!(interpolate_frame(from, to, 1.0), to);
    assert_eq!(interpolate_frame(from, to, -1.0), from);
    assert_eq!(interpolate_frame(from, to, 2.0), to);
    let half = interpolate_frame(from, to, 0.5);
    assert_eq!(half.origin.x, 250.0);
    assert_eq!(half.size.width, 400.0);
}

/// Easing is anchored at both ends and monotonic in between; ease-out is
/// ahead of linear in the first half.
#[test]
fn easing_is_anchored_and_front_loaded() {
    assert_eq!(ease_out_cubic(0.0), 0.0);
    assert_eq!(ease_out_cubic(1.0), 1.0);
    assert!(ease_out_cubic(0.5) > 0.5);
    let mut previous = 0.0;
    for step in 0..=10 {
        let value = ease_out_cubic(f64::from(step) / 10.0);
        assert!(value >= previous);
        previous = value;
    }
}

/// The spec's frame follows the eased timeline, and the end of the
/// timeline is the exact target frame.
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

/// Per-frame axis classification: one moved axis writes one axis, both moved
/// axes write the whole frame (`size → position → size`), a still frame owes
/// no write at all.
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

/// The ladder drops a rung after consecutive over-budget frames and climbs
/// one after consecutive headroom frames, never past its floor or ceiling.
#[test]
fn frame_rate_drops_on_slow_frames_and_climbs_on_fast_ones() {
    let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
    assert_eq!(frame_hz_after(&spec, 60, 0, 0, 120), 60);
    assert_eq!(frame_hz_after(&spec, 60, 2, 0, 120), 30);
    assert_eq!(frame_hz_after(&spec, 30, 5, 0, 120), 30);
    assert_eq!(frame_hz_after(&spec, 60, 0, 4, 120), 90);
    assert_eq!(frame_hz_after(&spec, 90, 0, 4, 120), 120);
    assert_eq!(frame_hz_after(&spec, 120, 0, 9, 120), 120);
    // The ceiling is the caller's (the loop / display refresh), not the spec's.
    assert_eq!(frame_hz_after(&spec, 60, 0, 4, 60), 60);
    assert_eq!(frame_hz_after(&spec, 90, 0, 4, 60), 60);
    assert_eq!(frame_hz_after(&spec, 30, 0, 4, 120), 60);
}

/// A frame that overran its interval leaves room for one window; a cheap
/// frame writes the whole budget.
#[test]
fn frame_budget_staggers_when_the_previous_frame_overran() {
    let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
    let interval = spec.interval(60);
    assert_eq!(frame_write_budget(&spec, None, 60), 2);
    assert_eq!(frame_write_budget(&spec, Some(interval / 2), 60), 2);
    assert_eq!(frame_write_budget(&spec, Some(interval * 2), 60), 1);
}

/// The landing write is strict, not tolerance-based: the frame the user sees
/// ends exactly on the target.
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

/// The budget counts platform writes, not windows: a whole-frame write is the
/// `size → position → size` protocol, so one window can spend three of the
/// two-write budget and the second window waits.
/// The geometry comes from ticket 01; the sheen profiles are the system
/// measurements, kept as nine stops per state so the Apple adapter only maps
/// values. `inactive` is the measured near-white translucent layer: 20% alpha
/// falling to 16% with a 0.5pt bright rim at both poles.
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

/// The system reveals the glyphs as a group: the pointer on any one button's
/// hit rect shows all three, and leaving every button hides all three.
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
fn the_budget_counts_platform_writes() {
    assert_eq!(frame_write_operations(WriteAxes::PositionOnly), 1);
    assert_eq!(frame_write_operations(WriteAxes::SizeOnly), 1);
    assert_eq!(frame_write_operations(WriteAxes::Full), 3);
    let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
    assert_eq!(spec.max_writes_per_frame, 2);
}

/// The animation's frame-rate ceiling is the display's measured refresh rate
/// (ADR-0046 §2): 60/90/120 Hz each cap at their own rate, and an unreadable
/// rate falls back to the engine loop rate.
#[test]
fn the_frame_rate_ceiling_follows_the_display_or_the_loop_rate() {
    const LOOP_HZ: u32 = 60;
    assert_eq!(frame_rate_ceiling_hz(Some(60.0), LOOP_HZ), 60);
    assert_eq!(frame_rate_ceiling_hz(Some(90.0), LOOP_HZ), 90);
    assert_eq!(frame_rate_ceiling_hz(Some(120.0), LOOP_HZ), 120);
    assert_eq!(frame_rate_ceiling_hz(None, LOOP_HZ), LOOP_HZ);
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
    assert_eq!(crate::BACKDROP_FOCUSED_TRANSITION_DURATION_MS, 200);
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
