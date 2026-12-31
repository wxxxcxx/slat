use super::StandInControlLayers;
use super::band::{
    band_crop_pixels, flipped_frame, ramp_image, unflipped_frame, veil_alpha, veil_alpha_at,
    veil_plateau_fractions,
};
use crate::presentation_specs::StandInControlsPresentationSpec;
use crate::snapshot_image::decode_png;
use objc2_core_foundation::{CFMutableData, CFString};
use objc2_image_io::CGImageDestination;
use objc2_quartz_core::CALayer;
use slat_platform_api::legacy::{
    Rect, Size, StandInControl, StandInControlState, StandInControlsPresentation, WindowScreenshot,
};

fn encode_png(image: &objc2_core_graphics::CGImage) -> WindowScreenshot {
    let data = CFMutableData::new(None, 0).expect("PNG buffer");
    let destination = unsafe {
        CGImageDestination::with_data(&data, &CFString::from_static_str("public.png"), 1, None)
    }
    .expect("PNG destination");
    unsafe { destination.add_image(image, None) };
    assert!(unsafe { destination.finalize() });
    WindowScreenshot {
        data: data.to_vec(),
        pixel_width: objc2_core_graphics::CGImage::width(Some(image)) as u32,
        pixel_height: objc2_core_graphics::CGImage::height(Some(image)) as u32,
        decoded_rgba: None,
    }
}

#[test]
fn control_layers_attach_real_cgimage_contents_and_refresh_safely() {
    // Regression: `new` used to pass the address of a `CFRetained<CGImage>`
    // wrapper to `setContents`, so the layer treated stack memory as an
    // object and the daemon crashed in `objc_lookUpImpOrForward` the first
    // time a stand-in was presented.
    let spec = StandInControlsPresentationSpec::default();
    let band_layer = CALayer::new();
    let control_layer = CALayer::new();
    let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);

    let veil = layers.veil.as_ref().expect("the blur band has a veil");
    assert!(unsafe { veil.contents() }.is_some());
    let band_mask = layers.band_mask.as_ref().expect("the band has a mask");
    assert!(unsafe { band_mask.contents() }.is_some());

    layers.set_standin_size(Size::new(400.0, 300.0));
    let image = ramp_image(&spec, default_band(), 1.0).expect("ramp image");
    layers.set_snapshot_image(decode_png(&encode_png(&image).data));
    let band = layers.band.as_ref().expect("the blur band exists");
    assert!(
        unsafe { band.contents() }.is_some(),
        "the band holds a real CGImage after a snapshot refresh"
    );
    assert!(!band.isHidden());

    layers.present(&StandInControlsPresentation {
        controls: vec![StandInControlState {
            control: StandInControl::Close,
            enabled: true,
        }],
        hovered: Some(StandInControl::Close),
        pressed: Some(StandInControl::Close),
        focused: true,
    });
    layers.set_visible(true);
    assert!(layers.controls_visible());
    assert!(layers.controls_opacity() > 0.0);
}

#[test]
fn control_layers_attach_only_to_their_dedicated_overlay_layers() {
    // Regression: the band used to be added to the snapshot image view's
    // layer and the cluster straight to the effect view's layer. AppKit
    // re-inserts a view's own content layers (the picture, the
    // visual-effect backdrop) above raw sublayers, so the band was
    // composited underneath the opaque snapshot and the cluster underneath
    // the snapshot view. Both looked correct as CALayer objects but never
    // reached a pixel. The overlays own the z-order now, and the image
    // layer must stay untouched.
    let spec = StandInControlsPresentationSpec::default();
    let band_layer = CALayer::new();
    let control_layer = CALayer::new();
    let image_layer = CALayer::new();
    let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);

    let count = |layer: &CALayer| unsafe { layer.sublayers() }.map_or(0, |list| list.count());
    assert_eq!(
        count(&band_layer),
        2,
        "band and veil live on the band overlay"
    );
    assert_eq!(
        count(&control_layer),
        1,
        "the cluster container lives on the control overlay"
    );
    assert_eq!(
        count(&image_layer),
        0,
        "nothing attaches to the image layer"
    );

    layers.set_standin_size(Size::new(400.0, 300.0));
    layers.present(&StandInControlsPresentation {
        controls: vec![StandInControlState {
            control: StandInControl::Close,
            enabled: true,
        }],
        hovered: Some(StandInControl::Close),
        pressed: None,
        focused: true,
    });
    layers.set_visible(true);

    let frames = layers.button_frames();
    assert_eq!(frames.len(), 1, "the presented button is drawn");
    assert!((frames[0].1.size.width - spec.button_diameter).abs() < f64::EPSILON);
    assert!(layers.controls_opacity() > 0.9, "the cluster is faded in");
}

fn cluster_states() -> Vec<StandInControlState> {
    StandInControl::ALL
        .iter()
        .map(|control| StandInControlState {
            control: *control,
            enabled: true,
        })
        .collect()
}

/// Four hover states x three buttons: the pointer on any one button reveals
/// all three glyphs (the system asks the group), and leaving every button
/// hides all three, whatever the focus state.
#[test]
fn hovering_any_button_reveals_all_three_glyphs() {
    let spec = StandInControlsPresentationSpec::default();
    let band_layer = CALayer::new();
    let control_layer = CALayer::new();
    let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);
    layers.set_standin_size(Size::new(400.0, 300.0));
    for focused in [false, true] {
        for hovered in [
            None,
            Some(StandInControl::Close),
            Some(StandInControl::Minimize),
            Some(StandInControl::Fullscreen),
        ] {
            layers.present(&StandInControlsPresentation {
                controls: cluster_states(),
                hovered,
                pressed: None,
                focused,
            });
            let hidden = layers.glyph_hidden_states();
            assert_eq!(hidden.len(), 3, "all three buttons are presented");
            for (control, is_hidden) in hidden {
                assert_eq!(
                    is_hidden,
                    hovered.is_none(),
                    "{control:?} with hovered={hovered:?}, focused={focused}"
                );
            }
        }
    }
}

/// Every button draws a nine-stop gradient that runs down the circle, so the
/// measured sheen profile lands on screen and no flat background fill remains.
#[test]
fn every_button_carries_a_vertical_nine_stop_sheen() {
    let spec = StandInControlsPresentationSpec::default();
    let band_layer = CALayer::new();
    let control_layer = CALayer::new();
    let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);
    layers.set_standin_size(Size::new(400.0, 300.0));
    layers.present(&StandInControlsPresentation {
        controls: cluster_states(),
        hovered: Some(StandInControl::Close),
        pressed: None,
        focused: true,
    });
    for control in StandInControl::ALL {
        let (stops, start, end) = layers.sheen(control).expect("the button is presented");
        assert_eq!(stops, 9, "{control:?}: nine measured stops");
        assert_eq!(start, (0.5, 1.0), "{control:?}: gradient starts at the top");
        assert_eq!(end, (0.5, 0.0), "{control:?}: gradient ends at the bottom");
    }
}

#[test]
fn band_crop_maps_the_top_left_of_a_stretched_snapshot() {
    // The snapshot is stretched over the whole stand-in, so the band's
    // 120x44 pt corner is a proportional crop of the image pixels.
    assert_eq!(
        band_crop_pixels(
            800,
            600,
            Size::new(400.0, 300.0),
            Rect::new(0.0, 0.0, 120.0, 44.0)
        ),
        Some((240, 88))
    );
    assert_eq!(
        band_crop_pixels(
            800,
            600,
            Size::new(400.0, 300.0),
            Rect::new(0.0, 0.0, 800.0, 600.0)
        ),
        Some((800, 600))
    );
    assert_eq!(
        band_crop_pixels(
            0,
            600,
            Size::new(400.0, 300.0),
            Rect::new(0.0, 0.0, 120.0, 44.0)
        ),
        None
    );
}

fn default_spec() -> StandInControlsPresentationSpec {
    StandInControlsPresentationSpec::default()
}

fn default_band() -> Size {
    Size::new(120.0, 44.0)
}

#[test]
fn veil_is_fully_opaque_across_the_control_cluster() {
    let spec = default_spec();
    let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, default_band());
    // The plateau is the cluster hit envelope: 73 x 33 points, i.e. the
    // three 14pt buttons, their 9pt gaps, the 9pt leading inset and the 4pt
    // hit padding.
    assert!((plateau_x * spec.band_width - 73.0).abs() < 1e-9);
    assert!((plateau_y * spec.band_height - 33.0).abs() < 1e-9);

    for (x, y) in [
        (0.0, 0.0),
        (plateau_x, 0.0),
        (0.0, plateau_y),
        (plateau_x, plateau_y),
        (plateau_x * 0.5, plateau_y * 0.5),
    ] {
        assert_eq!(
            veil_alpha(&spec, default_band(), x, y, 1.0),
            1.0,
            "({x}, {y}) must be fully opaque, not {plateau_x}-scaled"
        );
    }

    // The snapshot's baked-in lights sit at roughly x 0..69, y 0..23 pt;
    // the whole light, not just its centre, stays under the plateau.
    let lights_right = 69.0 / spec.band_width;
    let lights_bottom = 23.0 / spec.band_height;
    for (x, y) in [
        (lights_right, 0.0),
        (0.0, lights_bottom),
        (lights_right, lights_bottom),
    ] {
        assert_eq!(veil_alpha(&spec, default_band(), x, y, 1.0), 1.0);
    }

    // The veil still eases back to a translucent fade past the plateau.
    assert!(
        veil_alpha(&spec, default_band(), 0.9, plateau_y * 0.5, 1.0) < 1.0,
        "the fade must not stay opaque"
    );
}

#[test]
fn veil_decays_monotonically_outside_the_plateau() {
    let spec = default_spec();
    let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, default_band());
    assert_eq!(
        veil_alpha(&spec, default_band(), plateau_x, plateau_y, 1.0),
        1.0
    );

    let mut previous = 1.0;
    for step in 0..=400 {
        let x = f64::from(step) / 400.0;
        let alpha = veil_alpha(&spec, default_band(), x, plateau_y * 0.5, 1.0);
        assert!(
            alpha <= previous + 1e-12,
            "the x ramp must not rise at {x}: {previous} -> {alpha}"
        );
        previous = alpha;
    }
    assert_eq!(
        veil_alpha(&spec, default_band(), 1.0, plateau_y * 0.5, 1.0),
        0.0
    );

    let mut previous = 1.0;
    for step in 0..=400 {
        let y = f64::from(step) / 400.0;
        let alpha = veil_alpha(&spec, default_band(), plateau_x * 0.5, y, 1.0);
        assert!(
            alpha <= previous + 1e-12,
            "the y ramp must not rise at {y}: {previous} -> {alpha}"
        );
        previous = alpha;
    }
    assert_eq!(
        veil_alpha(&spec, default_band(), plateau_x * 0.5, 1.0, 1.0),
        0.0
    );
    assert_eq!(veil_alpha(&spec, default_band(), 1.0, 1.0, 1.0), 0.0);
}

#[test]
fn veil_hands_off_from_the_plateau_without_an_edge() {
    let spec = default_spec();
    let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, default_band());
    let y = plateau_y * 0.5;
    let epsilon = 1e-4;

    let before = veil_alpha(&spec, default_band(), plateau_x - epsilon, y, 1.0);
    let at = veil_alpha(&spec, default_band(), plateau_x, y, 1.0);
    let after = veil_alpha(&spec, default_band(), plateau_x + epsilon, y, 1.0);
    assert!((before - at).abs() < 1e-9);
    assert_eq!(at, 1.0, "the plateau edge is fully opaque");
    assert!(
        (after - at).abs() < 1e-4,
        "the fade starts with zero slope, got {at} -> {after}"
    );

    // The hand-off is continuous for any configured fade strength: the
    // plateau stays opaque and only the curve past it moves.
    for veil in [0.5, 0.85, 0.95] {
        let spec = StandInControlsPresentationSpec {
            band_veil_alpha: veil,
            ..default_spec()
        };
        let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, default_band());
        let y = plateau_y * 0.5;
        let at = veil_alpha(&spec, default_band(), plateau_x, y, 1.0);
        let after = veil_alpha(&spec, default_band(), plateau_x + epsilon, y, 1.0);
        assert_eq!(at, 1.0, "the plateau ignores band_veil_alpha={veil}");
        assert!(
            (after - at).abs() < 1e-4,
            "veil {veil}: the plateau edge jumps {at} -> {after}"
        );

        // Dense sampling across the whole axis: the opaque plateau, the
        // hand-off, and the fade never step.
        let mut previous = 1.0;
        for step in 1..=2000 {
            let x = f64::from(step) / 2000.0;
            let alpha = veil_alpha(&spec, default_band(), x, y, 1.0);
            assert!(
                (previous - alpha).abs() < 0.02,
                "veil {veil}: jump at {x}: {previous} -> {alpha}"
            );
            previous = alpha;
        }
    }

    // No hard edge anywhere along the axis: a 1/1000 step never jumps.
    let mut previous = veil_alpha(&spec, default_band(), 0.0, y, 1.0);
    for step in 1..=1000 {
        let x = f64::from(step) / 1000.0;
        let alpha = veil_alpha(&spec, default_band(), x, y, 1.0);
        assert!(
            (previous - alpha).abs() < 0.02,
            "jump at {x}: {previous} -> {alpha}"
        );
        previous = alpha;
    }
}

#[test]
fn a_clamped_band_keeps_the_plateau_over_the_cluster() {
    let spec = default_spec();

    // A stand-in between the 84pt minimum and the 120pt design band gets a
    // clamped band whose ramp is stretched to its real width, so the
    // plateau must still measure 73 x 33 points on screen.
    let narrow = Size::new(84.0, 36.0);
    let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, narrow);
    assert!((plateau_x * narrow.width - 73.0).abs() < 1e-9);
    assert!((plateau_y * narrow.height - 33.0).abs() < 1e-9);
    assert_eq!(
        veil_alpha(&spec, narrow, 69.0 / 84.0, 23.0 / 36.0, 1.0),
        1.0,
        "the baked lights still sit inside the opaque plateau after clamping"
    );

    // A band smaller than the cluster in either axis holds full alpha on
    // that whole axis.
    let tiny = Size::new(60.0, 20.0);
    assert_eq!(veil_plateau_fractions(&spec, tiny), (1.0, 1.0));

    // The rasterised ramp follows the band's real size.
    let band_layer = CALayer::new();
    let control_layer = CALayer::new();
    let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);
    layers.set_standin_size(narrow);
    assert_eq!(layers.ramp_band, Some(narrow));
    assert!(
        unsafe { layers.veil.as_ref().expect("veil").contents() }.is_some(),
        "the veil is re-rasterised for the clamped band"
    );
}

#[test]
fn the_plateau_is_opaque_while_the_fade_stays_configurable() {
    let soft = StandInControlsPresentationSpec {
        band_veil_alpha: 0.5,
        ..default_spec()
    };
    let (plateau_x, plateau_y) = veil_plateau_fractions(&soft, default_band());
    assert_eq!(
        veil_alpha(&soft, default_band(), plateau_x * 0.5, plateau_y * 0.5, 1.0),
        1.0,
        "the plateau over the cluster is a spec, not a configurable strength"
    );

    // Past the plateau (and its hand-off) the configured alpha still sets
    // the fade strength: alpha scales linearly with band_veil_alpha.
    let (fade_x, fade_y) = (0.8, 0.8);
    let default_alpha = veil_alpha(&default_spec(), default_band(), fade_x, fade_y, 1.0);
    for (veil, expected_ratio) in [(0.5, 0.5 / 0.85), (0.95, 0.95 / 0.85)] {
        let spec = StandInControlsPresentationSpec {
            band_veil_alpha: veil,
            ..default_spec()
        };
        let alpha = veil_alpha(&spec, default_band(), fade_x, fade_y, 1.0);
        assert!(alpha < 1.0, "veil {veil}: the fade is not opaque");
        assert!(
            (alpha - default_alpha * expected_ratio).abs() < 1e-9,
            "veil {veil}: {alpha} should be {expected_ratio} of {default_alpha}"
        );
    }

    // The exponent still shapes the falloff once the plateau ends.
    let steep = StandInControlsPresentationSpec {
        band_fade_exponent: 3.0,
        ..default_spec()
    };
    let x = ((plateau_x + 1.0) / 2.0).min(0.95);
    assert!(
        veil_alpha(&steep, default_band(), x, plateau_y * 0.5, 1.0)
            < veil_alpha(&default_spec(), default_band(), x, plateau_y * 0.5, 1.0)
    );

    // `veil_alpha_at` keeps its axis semantics for direct callers.
    assert_eq!(veil_alpha_at(1.0, 0.0, 0.85, 1.2, 0.0, 0.0), 0.0);
    assert_eq!(veil_alpha_at(0.0, 1.0, 0.85, 1.2, 0.0, 0.0), 0.0);
    assert_eq!(veil_alpha_at(0.5, 0.5, 0.85, 1.2, 0.75, 0.75), 1.0);
}

#[test]
fn appkit_frames_flip_the_top_left_domain_origin() {
    let rect = Rect::new(10.0, 9.0, 120.0, 44.0);
    let frame = flipped_frame(rect, 300.0);
    assert_eq!(frame.origin.x, 10.0);
    assert_eq!(frame.origin.y, 300.0 - 9.0 - 44.0);
    assert_eq!(unflipped_frame(frame, 300.0), rect);
}

#[test]
fn height_change_keeps_band_and_buttons_at_the_top_left() {
    let spec = StandInControlsPresentationSpec::default();
    let band_layer = CALayer::new();
    let control_layer = CALayer::new();
    let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);
    layers.set_standin_size(Size::new(400.0, 300.0));
    layers.present(&StandInControlsPresentation {
        controls: cluster_states(),
        hovered: Some(StandInControl::Close),
        pressed: None,
        focused: true,
    });
    let band_before = layers.band_frame().expect("band frame");
    let buttons_before = layers.button_frames();
    assert_eq!(band_before.origin.y, 0.0);
    let close_before = buttons_before
        .iter()
        .find(|(control, _)| *control == StandInControl::Close)
        .expect("close button")
        .1;
    let top_y = |frame: Rect, height: f64| height - frame.origin.y - frame.size.height;
    assert_eq!(top_y(close_before, 300.0), 15.0);

    layers.set_standin_size(Size::new(400.0, 520.0));
    let band_after = layers.band_frame().expect("band frame after resize");
    assert_eq!(
        band_after.origin.y, 0.0,
        "the band stays pinned to the top edge after a height change"
    );
    let close_after = layers
        .button_frames()
        .into_iter()
        .find(|(control, _)| *control == StandInControl::Close)
        .expect("close button after resize")
        .1;
    assert_eq!(
        top_y(close_after, 520.0),
        top_y(close_before, 300.0),
        "the traffic light stays at the same top-left y after a height change"
    );
}
