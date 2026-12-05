use super::{
    BackdropColor, BackdropPresentationSpec, BackdropState, InteractionPresentationSpec,
    PresentationColor, PresentationWindowLevel, SLOT_DRAG_HANDLE_ENTER_DELAY,
    SLOT_DRAG_HANDLE_EXIT_DELAY, SlotDragHandlePresentationSpec, StandInPresentationSpec,
};

#[test]
fn configured_backdrop_colors_replace_only_the_configured_state() {
    let config = crate::config::BackdropConfig {
        enabled: true,
        focus: crate::config::BackdropStateConfig {
            background: BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44),
            border: BackdropColor::Semantic(PresentationColor::Accent),
        },
        ..crate::config::BackdropConfig::default()
    };
    let presentation = BackdropPresentationSpec::from_config(&config);
    let focus = presentation.style(BackdropState::Focus);
    assert_eq!(
        focus.background,
        BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44)
    );
    assert_eq!(
        focus.border,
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
}

#[test]
fn backdrop_layers_split_band_and_floating_overlay_paints() {
    let backdrop = BackdropPresentationSpec::default();

    // Focus stays a BelowNormal band with its material and border.
    let focus = backdrop
        .band_style(BackdropState::Focus)
        .expect("focus is a band state");
    assert!(focus.material.is_some());
    assert!(focus.border.is_some());
    assert!(backdrop.overlay_paint(BackdropState::Focus).is_none());

    // splitResize also stays on the band.
    let split = backdrop
        .band_style(BackdropState::SplitResize)
        .expect("split resize is a band state");
    assert!(split.background.is_some());
    assert!(split.border.is_some());

    // The maximized border is a resident band: the Underlay draws it in
    // the ring the real window leaves uncovered (ADR-0038 §6).
    assert!(
        backdrop.overlay_paint(BackdropState::Maximized).is_none(),
        "the Floating overlay no longer owns maximized"
    );
    let maximized = backdrop
        .band_style(BackdropState::Maximized)
        .expect("maximized is an Underlay band");
    assert_eq!(maximized.border_width, 1.0);
    assert!(maximized.background.is_none());

    // Drag outlines belong to the overlay, never to the band.
    for (drag, width) in [
        (BackdropState::DragSource, 3.0),
        (BackdropState::DragTarget, 2.0),
        (BackdropState::DragTargetActive, 4.0),
    ] {
        assert!(backdrop.band_style(drag).is_none(), "{drag:?}");
        let overlay = backdrop
            .overlay_paint(drag)
            .unwrap_or_else(|| panic!("{drag:?} belongs to the overlay"));
        assert_eq!(overlay.border_width, width, "{drag:?}");
    }

    // A configured drag background keeps the band tint while the overlay
    // alone draws the border.
    let mut configured = backdrop;
    configured.drag_target.background = BackdropColor::Rgba(1, 2, 3, 255);
    let band = configured
        .band_style(BackdropState::DragTarget)
        .expect("the configured drag tint is a band state");
    assert!(band.background.is_some());
    assert!(band.border.is_none());
    assert_eq!(band.border_width, 0.0);
    assert!(
        configured
            .overlay_paint(BackdropState::DragTarget)
            .is_some()
    );

    // No configured colours at all: neither presenter paints the state.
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
    assert_eq!(standin.corner_radius, 10.0);
    assert_eq!(standin.icon_side_fraction, 0.4);
    assert_eq!(standin.icon_max_side, 48.0);

    let backdrop = BackdropPresentationSpec::default();
    let focus = backdrop.style(BackdropState::Focus);
    assert_eq!(focus.window_level, PresentationWindowLevel::BelowNormal(1));
    assert_eq!(
        focus.border,
        BackdropColor::Semantic(PresentationColor::White)
    );
    assert_eq!(focus.border_width, 1.0);
    assert!(focus.material.is_some());
    assert!(backdrop.collection_behavior.transient);
    assert!(!backdrop.collection_behavior.can_join_all_spaces);
    assert_eq!(
        backdrop.style(BackdropState::Maximized).window_level,
        PresentationWindowLevel::BelowNormal(1)
    );
    for (drag, color, width, alpha) in [
        (
            BackdropState::DragSource,
            PresentationColor::White,
            3.0,
            0.92,
        ),
        (
            BackdropState::DragTarget,
            PresentationColor::Accent,
            2.0,
            0.58,
        ),
        (
            BackdropState::DragTargetActive,
            PresentationColor::White,
            4.0,
            1.0,
        ),
    ] {
        let style = backdrop.style(drag);
        assert_eq!(style.border, BackdropColor::Semantic(color), "{drag:?}");
        assert_eq!(style.border_width, width, "{drag:?}");
        assert_eq!(style.border_alpha, alpha, "{drag:?}");
        assert!(
            backdrop.band_style(drag).is_none(),
            "the Floating overlay owns drag outlines: {drag:?}"
        );
    }
    assert_eq!(
        backdrop.style(BackdropState::SplitResize).background,
        BackdropColor::Semantic(PresentationColor::Accent)
    );

    let interaction = InteractionPresentationSpec::default();
    assert_eq!(
        interaction.handle_window_level,
        PresentationWindowLevel::Floating
    );
    assert!(!interaction.collection_behavior.can_join_all_spaces);
    assert_eq!(interaction.handle_layer_z, 1.0);
    assert_eq!(interaction.decoration_layer_z, 0.0);
    assert_eq!(interaction.slot_drag_handle.top_inset, 6.0);
}

/// `.scratch/slot-drag-handle-top-center/spec.md`: the bar rides the gap above
/// the Slot's top edge, so its hit rect is wide and flat (36×10) and its dot
/// grid is 3 columns × 2 rows. The old 20×20 / 2×3 grip was a square pill; the
/// new one reads as a horizontal handle on a window's top edge.
#[test]
fn slot_drag_handle_grip_constants_match_the_top_center_table() {
    let spec = SlotDragHandlePresentationSpec::default();
    assert_eq!(spec.dot_count, (3, 2));
    assert_eq!(spec.dot_diameter, 3.0);
    assert_eq!(spec.dot_spacing, 4.0);
    assert_eq!(spec.grip_padding, 3.0);
    assert_eq!(spec.hit_size, (36.0, 10.0));
    assert_eq!(spec.corner_radius, 4.0);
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

    // The dot grid must fit inside the hit rect, or the grip would paint
    // past the hover geometry it lives in. The 10pt height is the tight
    // axis: two rows of 3pt dots 4pt apart occupy 7pt, so 1.5pt of slack
    // remains per side — less than `grip_padding`, which is why the
    // vertical assertion is `extent <= hit` while the horizontal one still
    // holds the padding.
    let (columns, rows) = spec.dot_count;
    let extent = |count| (count - 1) as f64 * spec.dot_spacing + spec.dot_diameter;
    assert!(extent(columns) + 2.0 * spec.grip_padding <= spec.hit_size.0);
    assert!(extent(rows) <= spec.hit_size.1);
}
