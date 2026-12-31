//! Tick-driven Toast lifetime tracks and plate style builders.
//!
//! The Toast lifetime used to be a Core Animation group whose delegate removed
//! the card when it ended. It is now a pure function of progress: the single
//! tick passes `now` to `ToastRegistry::advance`, which samples the same
//! slide-in → dwell → slide-out beats and writes the layer directly.

#[cfg(test)]
use crate::overlay::{place_layer, without_implicit_animations};
#[cfg(test)]
use crate::presentation;
#[cfg(test)]
use objc2::rc::Retained;
#[cfg(test)]
use objc2_core_foundation::CGSize;
#[cfg(test)]
use objc2_foundation::NSRect;
#[cfg(test)]
use objc2_quartz_core::{CATextLayer, kCAAlignmentCenter};
#[cfg(test)]
use slat_platform_api::legacy::ToastText;

#[cfg(test)]
use crate::presentation_specs::{
    BackdropPaint, TOAST_SHADOW_COLOR, ToastShadowSpec, ToastStrokeSpec,
};
use crate::presentation_specs::{TOAST_SLIDE_TRAVEL, ToastEasing, ToastPresentationSpec};

/// The card's visual pose at one progress point in its lifetime.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CardPose {
    pub(super) opacity: f64,
    pub(super) position_y: f64,
    pub(super) scale: f64,
}

/// Signed slide travel for the card: away from the anchored edge.
fn signed_travel(spec: &ToastPresentationSpec) -> f64 {
    if spec.position.is_top() {
        TOAST_SLIDE_TRAVEL
    } else if spec.position.is_bottom() {
        -TOAST_SLIDE_TRAVEL
    } else {
        -TOAST_SLIDE_TRAVEL * 0.5
    }
}

fn apply_easing(easing: ToastEasing, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match easing {
        ToastEasing::Linear => t,
        ToastEasing::EaseOut => slat_platform_api::legacy::ease_out_cubic(t),
    }
}

fn lerp(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

/// Sample the Toast card at `progress` in `0.0..=1.0` of its lifetime.
///
/// The beats match the old Core Animation keyframes exactly:
/// - appear: opacity `0 → 1`, position `final_y + travel → final_y`,
///   scale `0.96 → 1.0`, eased by the spec;
/// - hold: full opacity at `final_y` and scale `1.0`;
/// - leave: opacity `1 → 0`, position `final_y → final_y + travel`,
///   scale `1.0 → 0.96`, eased by the spec.
pub(super) fn card_pose(spec: &ToastPresentationSpec, final_y: f64, progress: f64) -> CardPose {
    let progress = progress.clamp(0.0, 1.0);
    let appear = spec.appear_fraction();
    let hold = spec.hold_fraction();
    let travel = signed_travel(spec);
    if progress <= appear {
        let local = if appear <= 0.0 {
            1.0
        } else {
            progress / appear
        };
        let eased = apply_easing(spec.easing, local);
        CardPose {
            opacity: lerp(0.0, 1.0, eased),
            position_y: lerp(final_y + travel, final_y, eased),
            scale: lerp(0.96, 1.0, eased),
        }
    } else if progress <= hold {
        CardPose {
            opacity: 1.0,
            position_y: final_y,
            scale: 1.0,
        }
    } else {
        let remaining = 1.0 - hold;
        let local = if remaining <= 0.0 {
            1.0
        } else {
            (progress - hold) / remaining
        };
        let eased = apply_easing(spec.easing, local);
        CardPose {
            opacity: lerp(1.0, 0.0, eased),
            position_y: lerp(final_y, final_y + travel, eased),
            scale: lerp(1.0, 0.96, eased),
        }
    }
}

/// Build the Toast plate and its text sublayer for the deterministic style
/// tests. Production cards use the native card builder in `card.rs`.
#[cfg(test)]
pub(super) fn build_toast(
    frame: NSRect,
    font_size: f64,
    text: &ToastText,
    spec: &ToastPresentationSpec,
) -> Retained<objc2_quartz_core::CALayer> {
    let container = objc2_quartz_core::CALayer::new();
    let text_layer = CATextLayer::new();
    without_implicit_animations(|| {
        place_layer(&container, frame);
        apply_plate(&container, spec);
        place_layer(&text_layer, text_frame(frame, spec));
        // SAFETY: the value is an `NSString`, which is what the layer's
        // `string` property accepts (a plain string or an attributed string).
        unsafe {
            text_layer.setString(Some(&any_text(&text.layer_string())));
        }
        text_layer.setFontSize(font_size);
        text_layer.setAlignmentMode(unsafe { kCAAlignmentCenter });
        text_layer.setWrapped(true);
        text_layer.setForegroundColor(Some(&paint_color(spec.color, 1.0)));
        container.addSublayer(&text_layer);
        // Start transparent: the tick-driven lifetime raises the opacity.
        container.setOpacity(0.0);
    });
    container
}

#[cfg(test)]
fn apply_plate(layer: &objc2_quartz_core::CALayer, spec: &ToastPresentationSpec) {
    layer.setCornerRadius(spec.corner_radius);
    layer.setBackgroundColor(Some(&paint_color(spec.background, spec.background_alpha)));
    apply_shadow(layer, spec.shadow);
    apply_stroke(layer, spec.stroke);
}

#[cfg(test)]
fn apply_shadow(layer: &objc2_quartz_core::CALayer, shadow: ToastShadowSpec) {
    let opacity: f32 = if shadow.enabled {
        shadow.opacity as f32
    } else {
        0.0
    };
    layer.setShadowColor(Some(&solid_color(TOAST_SHADOW_COLOR)));
    layer.setShadowOpacity(opacity);
    layer.setShadowRadius(shadow.radius);
    layer.setShadowOffset(CGSize::new(0.0, shadow.offset_y));
}

#[cfg(test)]
fn apply_stroke(layer: &objc2_quartz_core::CALayer, stroke: ToastStrokeSpec) {
    let width = stroke.width.max(0.0);
    layer.setBorderWidth(width);
    if width > 0.0 {
        layer.setBorderColor(Some(&solid_color(stroke.color)));
    } else {
        layer.setBorderColor(None);
    }
}

#[cfg(test)]
fn text_frame(container: NSRect, spec: &ToastPresentationSpec) -> NSRect {
    let width = (container.size.width - 2.0 * spec.padding_x).max(0.0);
    let height = (container.size.height - 2.0 * spec.padding_y).max(0.0);
    NSRect::new(
        objc2_foundation::NSPoint::new(spec.padding_x, spec.padding_y),
        objc2_foundation::NSSize::new(width, height),
    )
}

#[cfg(test)]
fn paint_color(
    color: slat_platform_api::legacy::BackdropColor,
    alpha: f64,
) -> Retained<objc2_core_graphics::CGColor> {
    presentation::backdrop_color(BackdropPaint { color, alpha }).CGColor()
}

#[cfg(test)]
fn solid_color(
    color: slat_platform_api::legacy::BackdropColor,
) -> Retained<objc2_core_graphics::CGColor> {
    paint_color(color, 1.0)
}

#[cfg(test)]
fn any_text(value: &str) -> Retained<objc2::runtime::AnyObject> {
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSString;
    // SAFETY: `NSString` is an `NSObject` and the cast only erases the concrete
    // class; the retained object stays alive through the returned handle.
    unsafe { Retained::cast_unchecked::<AnyObject>(NSString::from_str(value)) }
}

#[cfg(test)]
mod tests {
    use super::{build_toast, card_pose};
    use crate::presentation_specs::{ToastEasing, ToastPresentationSpec, ToastStrokeSpec};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use slat_platform_api::legacy::{ToastPosition, ToastText};

    fn plate_frame() -> NSRect {
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 100.0))
    }

    fn toast() -> ToastText {
        ToastText::new("3 / 4")
    }

    fn spec_styled() -> ToastPresentationSpec {
        ToastPresentationSpec {
            stroke: ToastStrokeSpec {
                color: crate::presentation_specs::TOAST_STROKE_COLOR,
                width: 2.0,
            },
            ..ToastPresentationSpec::default()
        }
    }

    /// The default plate: rounded, filled, shadowed by the spec's three values,
    /// with no border, holding exactly one text sublayer.
    #[test]
    fn the_plate_carries_the_spec_style_and_one_text_sublayer() {
        let spec = ToastPresentationSpec::default();
        let container = build_toast(plate_frame(), 32.0, &toast(), &spec);
        assert_eq!(container.cornerRadius(), spec.corner_radius);
        assert!(
            container.backgroundColor().is_some(),
            "the plate must paint its background"
        );
        assert_eq!(
            container.shadowOpacity(),
            spec.shadow.opacity as f32,
            "the default shadow is on at the spec's opacity"
        );
        assert_eq!(container.shadowRadius(), spec.shadow.radius);
        assert_eq!(
            container.shadowOffset().height,
            spec.shadow.offset_y,
            "the shadow falls by the spec's vertical offset"
        );
        assert_eq!(
            container.borderWidth(),
            0.0,
            "`stroke.width = 0` paints no border"
        );
        assert!(
            container.borderColor().is_none(),
            "a width-zero border keeps no colour to draw"
        );
        // SAFETY: the plate owns a `CATextLayer`, so the declared sublayer type
        // matches every element the array can hand out.
        let sublayers = unsafe { container.sublayers() }.expect("the plate owns the text sublayer");
        assert_eq!(sublayers.len(), 1, "the plate has exactly one child");
    }

    /// `shadow = false` must reach the layer as no shadow at all.
    #[test]
    fn disabling_the_shadow_zeroes_its_opacity() {
        let spec = ToastPresentationSpec {
            shadow: crate::presentation_specs::ToastShadowSpec {
                enabled: false,
                ..ToastPresentationSpec::default().shadow
            },
            ..ToastPresentationSpec::default()
        };
        let container = build_toast(plate_frame(), 32.0, &toast(), &spec);
        assert_eq!(container.shadowOpacity(), 0.0);
        assert!(
            spec.shadow.radius > 0.0,
            "the spec still carries a blur radius; only the switch is off"
        );
    }

    /// A configured stroke draws the border with the spec's width and colour.
    #[test]
    fn a_configured_stroke_paints_the_border() {
        let container = build_toast(plate_frame(), 32.0, &toast(), &spec_styled());
        assert_eq!(container.borderWidth(), 2.0);
        assert!(
            container.borderColor().is_some(),
            "a visible stroke needs its colour"
        );
    }

    /// The model state starts transparent; the tick-driven lifetime raises it.
    #[test]
    fn the_model_state_starts_transparent() {
        let spec = ToastPresentationSpec::default();
        let container = build_toast(plate_frame(), 32.0, &toast(), &spec);
        assert_eq!(container.opacity(), 0.0);
    }

    /// The pose beats: appear slides in and fades up, hold rests, leave slides
    /// back out and fades down.
    #[test]
    fn the_card_pose_follows_the_three_beats() {
        let spec = ToastPresentationSpec::default();
        let travel = crate::presentation_specs::TOAST_SLIDE_TRAVEL;
        let final_y = 100.0;
        let appear = spec.appear_fraction();
        let hold = spec.hold_fraction();

        let start = card_pose(&spec, final_y, 0.0);
        assert_eq!(start.opacity, 0.0);
        assert_eq!(start.position_y, final_y - travel * 0.5);
        assert_eq!(start.scale, 0.96);

        let landed = card_pose(&spec, final_y, appear);
        assert_eq!(landed.opacity, 1.0);
        assert_eq!(landed.position_y, final_y);
        assert_eq!(landed.scale, 1.0);

        let resting = card_pose(&spec, final_y, hold);
        assert_eq!(resting.opacity, 1.0);
        assert_eq!(resting.position_y, final_y);

        let gone = card_pose(&spec, final_y, 1.0);
        assert_eq!(gone.opacity, 0.0);
        assert_eq!(gone.position_y, final_y - travel * 0.5);
        assert_eq!(gone.scale, 0.96);
    }

    /// A bottom-anchored card slides from below, not from above.
    #[test]
    fn a_bottom_card_slides_from_the_other_side() {
        let spec = ToastPresentationSpec {
            position: ToastPosition::BottomCenter,
            ..ToastPresentationSpec::default()
        };
        let travel = crate::presentation_specs::TOAST_SLIDE_TRAVEL;
        let start = card_pose(&spec, 100.0, 0.0);
        assert_eq!(start.position_y, 100.0 - travel);
        assert_eq!(card_pose(&spec, 100.0, 1.0).position_y, 100.0 - travel);
    }

    /// Linear easing keeps the midpoint linear; ease-out front-loads it.
    #[test]
    fn easing_changes_the_midpoint_not_the_endpoints() {
        let linear = ToastPresentationSpec {
            easing: ToastEasing::Linear,
            ..ToastPresentationSpec::default()
        };
        let eased = ToastPresentationSpec {
            easing: ToastEasing::EaseOut,
            ..ToastPresentationSpec::default()
        };
        let mid = linear.appear_fraction() / 2.0;
        let linear_mid = card_pose(&linear, 100.0, mid).opacity;
        let eased_mid = card_pose(&eased, 100.0, mid).opacity;
        assert!((linear_mid - 0.5).abs() < 1e-9);
        assert!(eased_mid > linear_mid, "ease-out reaches opacity sooner");
    }
}

/// Every style number comes from the spec: the look is not reachable from a
/// deterministic test, so the rule is enforced structurally. A literal radius,
/// alpha or width in a style setter would be a second source of truth next to
/// `ToastPresentationSpec`.
#[test]
fn the_plate_style_has_no_platform_magic_numbers() {
    let production = include_str!("style.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split always yields the first part");
    let setters = [
        ".setCornerRadius(",
        ".setBackgroundColor(",
        ".setShadowColor(",
        ".setShadowOpacity(",
        ".setShadowRadius(",
        ".setBorderWidth(",
        ".setBorderColor(",
    ];
    let mut unexplained = Vec::new();
    for (index, line) in production.lines().enumerate() {
        if !setters.iter().any(|setter| line.contains(setter)) {
            continue;
        }
        // The style value must be threaded from the spec; a literal number in
        // the setter's argument is the second source of truth this guard bans.
        if line.chars().any(|character| character.is_ascii_digit()) {
            unexplained.push(format!("{}: {}", index + 1, line.trim()));
        }
    }
    assert!(
        unexplained.is_empty(),
        "toast style numbers must come from `ToastPresentationSpec`; \
         raw literals found: {unexplained:?}"
    );
}
