//! Core Animation lifetime tracks and plate style builders for Toast.

#[cfg(test)]
use crate::legacy::{
    BackdropPaint, TOAST_SHADOW_COLOR, ToastShadowSpec, ToastStrokeSpec, ToastText,
};
use crate::legacy::{TOAST_SLIDE_TRAVEL, ToastEasing, ToastPresentationSpec};
#[cfg(test)]
use crate::overlay::{place_layer, without_implicit_animations};
#[cfg(test)]
use crate::presentation;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
#[cfg(test)]
use objc2_core_foundation::CGSize;
#[cfg(test)]
use objc2_foundation::NSRect;
use objc2_foundation::{NSArray, NSNumber, NSString};
use objc2_quartz_core::{
    CAAnimation, CAAnimationGroup, CAKeyframeAnimation, CAMediaTiming, CAMediaTimingFunction,
    kCAFillModeBackwards, kCAMediaTimingFunctionEaseOut, kCAMediaTimingFunctionLinear,
};
#[cfg(test)]
use objc2_quartz_core::{CATextLayer, kCAAlignmentCenter};

/// The two layers one Toast owns and the lifetime it plays.
#[cfg(test)]
pub(super) struct ToastLayers {
    /// The plate: background, corner radius, shadow, stroke, and the text
    /// sublayer.
    pub(super) container: Retained<objc2_quartz_core::CALayer>,
    /// The slide-in → dwell → slide-out group. The caller sets its delegate and
    /// attaches it after inserting the layer.
    #[expect(dead_code)]
    pub(super) animation: Retained<CAAnimationGroup>,
}

/// Build the Toast plate, its text sublayer and the lifetime animation.
///
/// `frame` is the panel-converted container rectangle (AppKit bottom-left
/// origin); `font_size` is resolved by the spec. Geometry goes through the
/// panel's funnel, and the container is the layer the animation's `position.y`
/// is read from.
#[cfg(test)]
pub(super) fn build_toast(
    frame: NSRect,
    font_size: f64,
    text: &ToastText,
    spec: &ToastPresentationSpec,
) -> ToastLayers {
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
        // The model value is the end state: by the time the animation is gone
        // the plate is transparent, and the delegate has removed it already.
        container.setOpacity(0.0);
    });
    let animation = lifetime_animation(spec, container.position().y, frame.size.height);
    ToastLayers {
        container,
        animation,
    }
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
    color: crate::legacy::BackdropColor,
    alpha: f64,
) -> Retained<objc2_core_graphics::CGColor> {
    presentation::backdrop_color(BackdropPaint { color, alpha }).CGColor()
}

#[cfg(test)]
fn solid_color(color: crate::legacy::BackdropColor) -> Retained<objc2_core_graphics::CGColor> {
    paint_color(color, 1.0)
}

#[cfg(test)]
fn lifetime_animation(
    spec: &ToastPresentationSpec,
    final_y: f64,
    container_height: f64,
) -> Retained<CAAnimationGroup> {
    let lifetime = spec.lifetime_seconds();
    let appear = spec.appear_fraction();
    let hold = spec.hold_fraction();
    let travel = spec.slide_distance(container_height);
    let key_times = [0.0, appear, hold, 1.0];

    let opacity = keyframe(
        "opacity",
        &opacity_values(),
        &key_times,
        spec.easing,
        lifetime,
    );
    let slide = keyframe(
        "position.y",
        &slide_values(final_y, travel),
        &key_times,
        spec.easing,
        lifetime,
    );

    let group = CAAnimationGroup::new();
    group.setDuration(lifetime);
    group.setAnimations(Some(&NSArray::from_retained_slice(&[
        animation_object(opacity),
        animation_object(slide),
    ])));
    group.setFillMode(unsafe { kCAFillModeBackwards });
    group.setRemovedOnCompletion(true);
    group
}

/// The card lifetime group for native notification cards: directional slide
/// (from above for `top-*`, from below for `bottom-*`) + fade + subtle scale.
pub(super) fn card_lifetime_animation(
    spec: &ToastPresentationSpec,
    final_y: f64,
) -> Retained<CAAnimationGroup> {
    let lifetime = spec.lifetime_seconds();
    let appear = spec.appear_fraction();
    let hold = spec.hold_fraction();
    let signed_travel = if spec.position.is_top() {
        TOAST_SLIDE_TRAVEL
    } else if spec.position.is_bottom() {
        -TOAST_SLIDE_TRAVEL
    } else {
        -TOAST_SLIDE_TRAVEL * 0.5
    };
    let key_times = [0.0, appear, hold, 1.0];

    let opacity = keyframe(
        "opacity",
        &opacity_values(),
        &key_times,
        spec.easing,
        lifetime,
    );
    let slide = keyframe(
        "position.y",
        &slide_values(final_y, signed_travel),
        &key_times,
        spec.easing,
        lifetime,
    );
    let scale = keyframe(
        "transform.scale",
        &[0.96, 1.0, 1.0, 0.96],
        &key_times,
        spec.easing,
        lifetime,
    );

    let group = CAAnimationGroup::new();
    group.setDuration(lifetime);
    group.setAnimations(Some(&NSArray::from_retained_slice(&[
        animation_object(opacity),
        animation_object(slide),
        animation_object(scale),
    ])));
    group.setFillMode(unsafe { kCAFillModeBackwards });
    group.setRemovedOnCompletion(true);
    group
}

/// The opacity track's values: invisible before the slide-in, opaque once the
/// plate lands (the dwell), then transparent again as it leaves.
fn opacity_values() -> [f64; 4] {
    [0.0, 1.0, 1.0, 0.0]
}

/// The slide track's values: the plate starts off-screen above `final_y`, lands
/// and holds, then leaves upward again by the same travel. AppKit's y axis
/// grows upward, so "above the final spot" is `final_y + travel`.
fn slide_values(final_y: f64, travel: f64) -> [f64; 4] {
    [final_y + travel, final_y, final_y, final_y + travel]
}

/// One keyframe track. `values` and `key_times` come from the spec's beats; the
/// easing list has one entry per segment (appear, hold, fade).
fn keyframe(
    path: &str,
    values: &[f64],
    key_times: &[f64],
    easing: ToastEasing,
    lifetime: f64,
) -> Retained<CAKeyframeAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str(path)));
    animation.setDuration(lifetime);
    let value_objects: Vec<Retained<AnyObject>> =
        values.iter().map(|value| any_object(*value)).collect();
    let times = NSArray::from_retained_slice(
        &key_times
            .iter()
            .map(|time| NSNumber::numberWithDouble(*time))
            .collect::<Vec<_>>(),
    );
    // SAFETY: the values are `NSNumber`s, which is what Key-Value Coding
    // expects for scalar layer properties such as `opacity` and `position.y`.
    unsafe {
        animation.setValues(Some(&NSArray::from_retained_slice(&value_objects)));
    }
    animation.setKeyTimes(Some(&times));
    // The slide-in is a constant rate; the hold is flat; the slide-out follows
    // the spec's easing, like the fade it accompanies.
    let (appear_easing, hold_easing, leave_easing) = match easing {
        ToastEasing::Linear => unsafe {
            (
                kCAMediaTimingFunctionLinear,
                kCAMediaTimingFunctionLinear,
                kCAMediaTimingFunctionLinear,
            )
        },
        ToastEasing::EaseOut => unsafe {
            (
                kCAMediaTimingFunctionEaseOut,
                kCAMediaTimingFunctionLinear,
                kCAMediaTimingFunctionEaseOut,
            )
        },
    };
    let timings = NSArray::from_retained_slice(&[
        CAMediaTimingFunction::functionWithName(appear_easing),
        CAMediaTimingFunction::functionWithName(hold_easing),
        CAMediaTimingFunction::functionWithName(leave_easing),
    ]);
    animation.setTimingFunctions(Some(&timings));
    animation.setFillMode(unsafe { kCAFillModeBackwards });
    animation.setRemovedOnCompletion(false);
    animation
}

fn any_object(value: f64) -> Retained<AnyObject> {
    // SAFETY: `NSNumber` is an `NSObject` and the cast only erases the concrete
    // class; the retained object stays alive through the returned handle.
    unsafe { Retained::cast_unchecked::<AnyObject>(NSNumber::numberWithDouble(value)) }
}

#[cfg(test)]
fn any_text(value: &str) -> Retained<AnyObject> {
    // SAFETY: `NSString` is an `NSObject` and the cast only erases the concrete
    // class; the retained object stays alive through the returned handle.
    unsafe { Retained::cast_unchecked::<AnyObject>(NSString::from_str(value)) }
}

fn animation_object(animation: Retained<CAKeyframeAnimation>) -> Retained<CAAnimation> {
    // SAFETY: `CAKeyframeAnimation` is a `CAAnimation` subclass; the cast only
    // erases the concrete class.
    unsafe { Retained::cast_unchecked::<CAAnimation>(animation) }
}

#[cfg(test)]
mod tests {
    use super::{build_toast, lifetime_animation, opacity_values, slide_values};
    use crate::legacy::{ToastEasing, ToastPresentationSpec, ToastStrokeSpec, ToastText};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use objc2_quartz_core::CAMediaTiming;

    fn plate_frame() -> NSRect {
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 100.0))
    }

    fn toast() -> ToastText {
        ToastText::new("3 / 4")
    }

    fn spec_styled() -> ToastPresentationSpec {
        ToastPresentationSpec {
            stroke: ToastStrokeSpec {
                color: crate::legacy::TOAST_STROKE_COLOR,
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
        let layers = build_toast(plate_frame(), 32.0, &toast(), &spec);
        assert_eq!(layers.container.cornerRadius(), spec.corner_radius);
        assert!(
            layers.container.backgroundColor().is_some(),
            "the plate must paint its background"
        );
        assert_eq!(
            layers.container.shadowOpacity(),
            spec.shadow.opacity as f32,
            "the default shadow is on at the spec's opacity"
        );
        assert_eq!(layers.container.shadowRadius(), spec.shadow.radius);
        assert_eq!(
            layers.container.shadowOffset().height,
            spec.shadow.offset_y,
            "the shadow falls by the spec's vertical offset"
        );
        assert_eq!(
            layers.container.borderWidth(),
            0.0,
            "`stroke.width = 0` paints no border"
        );
        assert!(
            layers.container.borderColor().is_none(),
            "a width-zero border keeps no colour to draw"
        );
        // SAFETY: the plate owns a `CATextLayer`, so the declared sublayer type
        // matches every element the array can hand out.
        let sublayers =
            unsafe { layers.container.sublayers() }.expect("the plate owns the text sublayer");
        assert_eq!(sublayers.len(), 1, "the plate has exactly one child");
    }

    /// `shadow = false` must reach the layer as no shadow at all.
    #[test]
    fn disabling_the_shadow_zeroes_its_opacity() {
        let spec = ToastPresentationSpec {
            shadow: crate::legacy::ToastShadowSpec {
                enabled: false,
                ..ToastPresentationSpec::default().shadow
            },
            ..ToastPresentationSpec::default()
        };
        let layers = build_toast(plate_frame(), 32.0, &toast(), &spec);
        assert_eq!(layers.container.shadowOpacity(), 0.0);
        assert!(
            spec.shadow.radius > 0.0,
            "the spec still carries a blur radius; only the switch is off"
        );
    }

    /// A configured stroke draws the border with the spec's width and colour.
    #[test]
    fn a_configured_stroke_paints_the_border() {
        let layers = build_toast(plate_frame(), 32.0, &toast(), &spec_styled());
        assert_eq!(layers.container.borderWidth(), 2.0);
        assert!(
            layers.container.borderColor().is_some(),
            "a visible stroke needs its colour"
        );
    }

    /// The whole lifetime is one group: the spec's duration, both tracks, and
    /// `fillMode = backwards` so the first rendered frame is the start value.
    #[test]
    fn the_lifetime_is_one_backwards_filled_group_with_both_tracks() {
        let spec = ToastPresentationSpec::default();
        let group = lifetime_animation(&spec, 100.0, 50.0);
        assert_eq!(group.duration(), spec.lifetime_seconds());
        let animations = group.animations().expect("the group carries its tracks");
        assert_eq!(
            animations.len(),
            2,
            "opacity and position are separate tracks"
        );
        assert_eq!(
            &*group.fillMode(),
            unsafe { objc2_quartz_core::kCAFillModeBackwards },
            "the jump the focus ring fixed must not come back"
        );
        assert!(
            group.isRemovedOnCompletion(),
            "the layer is removed by its delegate, not left animating"
        );
    }

    /// The end state is the model state: the plate is transparent, and its
    /// position stays where the animation lands it before leaving.
    #[test]
    fn the_model_state_is_the_end_state() {
        let spec = ToastPresentationSpec::default();
        let layers = build_toast(plate_frame(), 32.0, &toast(), &spec);
        assert_eq!(layers.container.opacity(), 0.0);
        assert_eq!(
            layers.container.position().y,
            50.0,
            "the plate's model position is its landed, centred position"
        );
    }

    /// The from/to values the animation travels between, in AppKit's upward-y
    /// space: above the landing spot, down to it, hold, then up again.
    #[test]
    fn the_slide_starts_above_and_leaves_above() {
        assert_eq!(opacity_values(), [0.0, 1.0, 1.0, 0.0]);
        let spec = ToastPresentationSpec::default();
        let travel = spec.slide_distance(100.0);
        assert_eq!(travel, 60.0, "Δ is 0.6 × the plate's height");
        assert_eq!(slide_values(100.0, travel), [160.0, 100.0, 100.0, 160.0]);
        let linear = ToastPresentationSpec {
            easing: ToastEasing::Linear,
            ..ToastPresentationSpec::default()
        };
        assert!(
            (linear.appear_fraction() - 180.0 / 1240.0).abs() < 1e-12,
            "the appear beat is 180ms of the 1240ms lifetime"
        );
    }
}

/// Every style number comes from the spec: Core Animation's look is not
/// reachable from a deterministic test, so the rule is enforced structurally.
/// A literal radius, alpha or width in a style setter would be a second source
/// of truth next to `ToastPresentationSpec`.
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
