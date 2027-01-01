//! The AppKit half of a Split Divider: what its rail strips and grip pill look
//! like on a `CALayer`.
//!
//! [`super::divider`] decides the geometry and the colours as pure arithmetic;
//! this module only maps a [`DividerPaint`] onto layers, the way
//! `super::panel` maps engine rectangles onto frames. Two rules live here:
//!
//! * Every rail strip carries the same two-end fade — transparent, opaque
//!   plateau, transparent — along the seam axis, so two strips of one seam
//!   fade as a single line.
//! * Only the `Dragging` rail has a glow. Core Animation derives a layer's
//!   shadow from its own alpha channel, and no `shadowPath` is ever supplied
//!   (as the retired focus ring did): a path would cast the shadow of a solid rectangle.

use super::divider::DividerPaint;
use crate::presentation;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSColor;
use objc2_core_foundation::{CGPoint, CGSize};
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSArray, NSNumber};
use objc2_quartz_core::{CAGradientLayer, CALayer, CATransaction};
use slat_core::SplitOrientation;
use slat_platform_api::legacy::{RAIL_FADE_LOCATIONS, SplitHandlePlacement};

/// The empty rail strip a divider grows its runs from: a gradient layer with
/// no content of its own. Its shadow must spill past the strip's hairline
/// frame, so it does not clip to bounds.
pub(super) fn rail_layer(z: f64) -> Retained<CAGradientLayer> {
    let layer = CAGradientLayer::new();
    layer.setMasksToBounds(false);
    layer.setZPosition(z);
    layer
}

/// The empty grip pill: a plain layer the paint rounds into a capsule.
pub(super) fn pill_layer(z: f64) -> Retained<CALayer> {
    let layer = CALayer::new();
    layer.setZPosition(z);
    layer
}

/// Write the state's look onto one divider's layers: the fade, the rail
/// colour and glow on every strip, and the capsule fill and hairline border
/// on the pill. Implicit actions are off, so a state change never animates.
pub(super) fn paint(
    strips: &[Retained<CAGradientLayer>],
    pill: &CALayer,
    placement: &SplitHandlePlacement,
    drawn: DividerPaint,
) {
    let rail = presentation::color(drawn.rail_color)
        .colorWithAlphaComponent(drawn.rail_alpha)
        .CGColor();
    let fill = presentation::color(drawn.pill_fill).CGColor();
    let border = presentation::color(drawn.pill_border).CGColor();
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    for strip in strips {
        set_fade(strip, placement.orientation, &rail);
        set_glow(strip, &rail, drawn.glow_radius, drawn.glow_opacity);
    }
    pill.setBackgroundColor(Some(&fill));
    pill.setBorderWidth(drawn.pill_border_width);
    pill.setBorderColor(Some(&border));
    pill.setCornerRadius(drawn.pill_thickness / 2.0);
    CATransaction::commit();
}

/// The two-end fade along the seam: a `Horizontal` split's seam runs top to
/// bottom, a `Vertical` split's runs left to right.
fn set_fade(strip: &CAGradientLayer, orientation: SplitOrientation, opaque: &CGColor) {
    let clear = NSColor::clearColor().CGColor();
    let stops = [clear.as_ref(), opaque, opaque, clear.as_ref()]
        .map(|color| unsafe { &*(color as *const CGColor).cast::<AnyObject>() });
    let colors = NSArray::from_slice(&stops);
    // SAFETY: every element of `stops` is a `CGColor`, which is what
    // `setColors:` expects.
    unsafe { strip.setColors(Some(&colors)) };
    let locations = RAIL_FADE_LOCATIONS.map(NSNumber::numberWithDouble);
    strip.setLocations(Some(&NSArray::from_retained_slice(&locations)));
    let (start, end) = match orientation {
        SplitOrientation::Horizontal => (CGPoint::new(0.5, 0.0), CGPoint::new(0.5, 1.0)),
        SplitOrientation::Vertical => (CGPoint::new(0.0, 0.5), CGPoint::new(1.0, 0.5)),
    };
    strip.setStartPoint(start);
    strip.setEndPoint(end);
}

/// The dragging rail's soft glow. A zero radius or opacity clears it, so a
/// divider that leaves `Dragging` never keeps a stale halo.
fn set_glow(strip: &CAGradientLayer, rail: &CGColor, radius: f64, opacity: f64) {
    let glowing = radius > 0.0 && opacity > 0.0;
    strip.setShadowColor(glowing.then_some(rail));
    strip.setShadowOpacity(if glowing { opacity as f32 } else { 0.0 });
    strip.setShadowRadius(radius);
    strip.setShadowOffset(CGSize::new(0.0, 0.0));
}
