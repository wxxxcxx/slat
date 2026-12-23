//! Explicit Core Animation transitions for the unified Space focus frame
//! (`BackdropSurfaceKey::Focused`, shared by both `Focused` and `Maximized`).
//!
//! Model properties are always written inside `without_implicit_animations`
//! after the panel frame is resized to the union of the starting and target
//! rects; every geometry and style change is then driven by explicit
//! `CABasicAnimation`s whose `fromValue` and `toValue` are expressed in the
//! *new* panel's coordinate space. This eliminates coordinate-shift jumps when
//! the `NSPanel` grows/moves and smoothly redirects mid-flight transitions.

use super::plan::{padded_panel_rect, panel_layer_rect, union};
pub(super) use super::transition::{ActiveFocusTransition, focus_transition_duration};
use crate::presentation;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSColor;
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSNumber, NSPoint, NSRect, NSSize, NSString, NSValue};
use objc2_quartz_core::{
    CAAnimation, CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction,
    kCAMediaTimingFunctionEaseOut,
};
use spool_domain::{BackdropStyle, Rect};
use std::time::Instant;

impl ActiveFocusTransition {
    pub(super) fn from_snapshot(
        from: &FocusedSnapshot,
        to_rect: Rect,
        to_corner_radius: f64,
        started_at: Instant,
        duration: f64,
    ) -> Self {
        Self {
            from_rect: from.engine_rect,
            to_rect,
            from_style: from.style,
            from_corner_radius: from.corner_radius,
            to_corner_radius,
            started_at,
            duration,
        }
    }
}

/// Visual snapshot of the existing `Focused` layer before `apply` mutates the
/// panel frame or layer style.
pub(super) struct FocusedSnapshot {
    pub(super) engine_rect: Rect,
    pub(super) model_rect: Rect,
    pub(super) style: BackdropStyle,
    pub(super) corner_radius: f64,
    pub(super) model_corner_radius: f64,
    pub(super) border_width: f64,
    pub(super) border_color: Option<Retained<CGColor>>,
    pub(super) shadow_radius: f64,
    pub(super) shadow_opacity: f32,
    pub(super) shadow_color: Option<Retained<CGColor>>,
    pub(super) tint_color: Option<Retained<CGColor>>,
}

impl FocusedSnapshot {
    /// Capture the layer's live visual state. Geometry is sampled in global
    /// engine coordinates from `active_transition` so panel coordinate shifts
    /// before render-server commit can never misplace the starting rect; style
    /// properties read `presentationLayer()` when an animation is in flight.
    pub(super) fn capture(
        layer: &CALayer,
        tint: Option<&CALayer>,
        resting_rect: Rect,
        active_transition: Option<ActiveFocusTransition>,
        now: Instant,
        style: BackdropStyle,
        corner_radius: f64,
    ) -> Self {
        let in_flight = layer.animationKeys().is_some_and(|keys| !keys.is_empty());
        // SAFETY: reading `presentationLayer` on the main thread for a live
        // `CALayer` returns a temporary Core Animation presentation snapshot.
        let active = in_flight
            .then(|| unsafe { layer.presentationLayer() })
            .flatten();
        let source = active.as_deref().unwrap_or(layer);

        let (engine_rect, live_corner_radius) = active_transition
            .and_then(|transition| transition.sample_at(now))
            .unwrap_or((resting_rect, corner_radius));

        // SAFETY: same main-thread `presentationLayer` contract for `tint`.
        let active_tint = tint
            .filter(|_| in_flight)
            .and_then(|t| unsafe { t.presentationLayer() });
        let tint_source = active_tint.as_deref().or(tint);

        Self {
            engine_rect,
            model_rect: resting_rect,
            style,
            corner_radius: live_corner_radius,
            model_corner_radius: corner_radius,
            border_width: source.borderWidth(),
            border_color: source.borderColor(),
            shadow_radius: source.shadowRadius(),
            shadow_opacity: source.shadowOpacity(),
            shadow_color: source.shadowColor(),
            tint_color: tint_source.and_then(|t| t.backgroundColor()),
        }
    }

    pub(super) fn target_changed(
        &self,
        target_rect: Rect,
        target_corner_radius: f64,
        target_style: BackdropStyle,
    ) -> bool {
        self.model_rect != target_rect
            || (self.model_corner_radius - target_corner_radius).abs() > 0.01
            || self.style != target_style
    }
}

/// Panel frame that covers both the starting visual rect (with its glow halo)
/// and the target plan's panel frame (with its glow halo).
pub(super) fn transition_panel_frame(
    from_rect: Rect,
    from_style: BackdropStyle,
    target_panel: Rect,
) -> Rect {
    union(padded_panel_rect(from_rect, from_style), target_panel)
}

/// Attach explicit `CABasicAnimation`s for every changing geometry and style
/// property on the reused focus frame layer and its tint sublayer.
///
/// The caller must already have written the final target model values inside
/// `without_implicit_animations` in `panel`'s coordinate space.
pub(super) fn animate_focus_transition(
    layer: &CALayer,
    tint: Option<&CALayer>,
    from: &FocusedSnapshot,
    to_rect: Rect,
    to_corner_radius: f64,
    to_style: BackdropStyle,
    panel: Rect,
    duration: f64,
) {
    let timing = unsafe { CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut) };

    let from_local = panel_layer_rect(from.engine_rect, panel);
    let to_local = panel_layer_rect(to_rect, panel);

    if from_local != to_local {
        add_point_animation(
            layer,
            "position",
            "spool.focus.position",
            rect_center(from_local),
            rect_center(to_local),
            duration,
            &timing,
        );
        add_rect_animation(
            layer,
            "bounds",
            "spool.focus.bounds",
            rect_bounds(from_local),
            rect_bounds(to_local),
            duration,
            &timing,
        );
        if let Some(tint) = tint {
            add_point_animation(
                tint,
                "position",
                "spool.focus.tint.position",
                local_center(from_local),
                local_center(to_local),
                duration,
                &timing,
            );
            add_rect_animation(
                tint,
                "bounds",
                "spool.focus.tint.bounds",
                rect_bounds(from_local),
                rect_bounds(to_local),
                duration,
                &timing,
            );
        }
    }

    if (from.corner_radius - to_corner_radius).abs() > 0.01 {
        add_scalar_animation(
            layer,
            "cornerRadius",
            "spool.focus.cornerRadius",
            from.corner_radius,
            to_corner_radius,
            duration,
            &timing,
        );
        if let Some(tint) = tint {
            add_scalar_animation(
                tint,
                "cornerRadius",
                "spool.focus.tint.cornerRadius",
                from.corner_radius,
                to_corner_radius,
                duration,
                &timing,
            );
        }
    }

    let to_border_width = if to_style.border.is_some() {
        to_style.border_width
    } else {
        0.0
    };
    if (from.border_width - to_border_width).abs() > 0.01 {
        add_scalar_animation(
            layer,
            "borderWidth",
            "spool.focus.borderWidth",
            from.border_width,
            to_border_width,
            duration,
            &timing,
        );
    }

    let clear = clear_cg_color();
    let to_border_color = to_style
        .border
        .map(|paint| presentation::backdrop_color(paint).CGColor())
        .unwrap_or_else(|| clear.clone());
    let from_border_color = from.border_color.clone().unwrap_or_else(|| clear.clone());
    if from.style.border != to_style.border {
        add_color_animation(
            layer,
            "borderColor",
            "spool.focus.borderColor",
            &from_border_color,
            &to_border_color,
            duration,
            &timing,
        );
    }

    let (to_shadow_radius, to_shadow_opacity) = to_style
        .glow()
        .map(|(radius, opacity)| (radius, opacity as f32))
        .unwrap_or((0.0, 0.0));
    if (from.shadow_radius - to_shadow_radius).abs() > 0.01 {
        add_scalar_animation(
            layer,
            "shadowRadius",
            "spool.focus.shadowRadius",
            from.shadow_radius,
            to_shadow_radius,
            duration,
            &timing,
        );
    }
    if (from.shadow_opacity - to_shadow_opacity).abs() > 0.005 {
        add_scalar_animation(
            layer,
            "shadowOpacity",
            "spool.focus.shadowOpacity",
            f64::from(from.shadow_opacity),
            f64::from(to_shadow_opacity),
            duration,
            &timing,
        );
    }
    if let (Some(from_sc), Some(to_sc)) = (
        from.shadow_color
            .as_ref()
            .filter(|_| from.shadow_opacity > 0.0),
        to_style
            .glow()
            .and(to_style.border)
            .map(|paint| presentation::backdrop_color(paint).CGColor()),
    ) && from.style.border != to_style.border
    {
        add_color_animation(
            layer,
            "shadowColor",
            "spool.focus.shadowColor",
            from_sc,
            &to_sc,
            duration,
            &timing,
        );
    }

    if let Some(tint) = tint
        && from.style.background != to_style.background
    {
        let from_tint = from.tint_color.clone().unwrap_or_else(|| clear.clone());
        let to_tint = to_style
            .background
            .map(|paint| presentation::backdrop_color(paint).CGColor())
            .unwrap_or(clear);
        add_color_animation(
            tint,
            "backgroundColor",
            "spool.focus.tint.backgroundColor",
            &from_tint,
            &to_tint,
            duration,
            &timing,
        );
    }
}

pub(super) fn clear_cg_color() -> Retained<CGColor> {
    NSColor::clearColor().CGColor()
}

fn rect_center(rect: Rect) -> NSPoint {
    NSPoint::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

fn local_center(rect: Rect) -> NSPoint {
    NSPoint::new(rect.size.width / 2.0, rect.size.height / 2.0)
}

fn rect_bounds(rect: Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(rect.size.width, rect.size.height),
    )
}

fn add_point_animation(
    layer: &CALayer,
    key_path: &str,
    anim_key: &str,
    from: NSPoint,
    to: NSPoint,
    duration: f64,
    timing: &CAMediaTimingFunction,
) {
    // SAFETY: `NSPoint` is a plain value type boxed into `NSValue`.
    let from_val = unsafe { NSValue::valueWithPoint(from) };
    let to_val = unsafe { NSValue::valueWithPoint(to) };
    add_object_animation(
        layer, key_path, anim_key, &from_val, &to_val, duration, timing,
    );
}

fn add_rect_animation(
    layer: &CALayer,
    key_path: &str,
    anim_key: &str,
    from: NSRect,
    to: NSRect,
    duration: f64,
    timing: &CAMediaTimingFunction,
) {
    // SAFETY: `NSRect` is a plain value type boxed into `NSValue`.
    let from_val = unsafe { NSValue::valueWithRect(from) };
    let to_val = unsafe { NSValue::valueWithRect(to) };
    add_object_animation(
        layer, key_path, anim_key, &from_val, &to_val, duration, timing,
    );
}

fn add_scalar_animation(
    layer: &CALayer,
    key_path: &str,
    anim_key: &str,
    from: f64,
    to: f64,
    duration: f64,
    timing: &CAMediaTimingFunction,
) {
    let from_val = NSNumber::numberWithDouble(from);
    let to_val = NSNumber::numberWithDouble(to);
    add_object_animation(
        layer, key_path, anim_key, &from_val, &to_val, duration, timing,
    );
}

fn add_color_animation(
    layer: &CALayer,
    key_path: &str,
    anim_key: &str,
    from: &Retained<CGColor>,
    to: &Retained<CGColor>,
    duration: f64,
    timing: &CAMediaTimingFunction,
) {
    // SAFETY: `CGColor` is toll-free bridged to an ObjC object accepted by
    // Core Animation KVC for `borderColor`, `shadowColor`, and `backgroundColor`.
    let from_ref = unsafe { &*Retained::as_ptr(from).cast::<AnyObject>() };
    let to_ref = unsafe { &*Retained::as_ptr(to).cast::<AnyObject>() };
    add_object_animation(
        layer, key_path, anim_key, from_ref, to_ref, duration, timing,
    );
}

fn add_object_animation(
    layer: &CALayer,
    key_path: &str,
    anim_key: &str,
    from: &AnyObject,
    to: &AnyObject,
    duration: f64,
    timing: &CAMediaTimingFunction,
) {
    let animation = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key_path)));
    unsafe {
        animation.setFromValue(Some(from));
        animation.setToValue(Some(to));
    }
    animation.setDuration(duration);
    animation.setTimingFunction(Some(timing));
    animation.setRemovedOnCompletion(true);
    // SAFETY: `CABasicAnimation` is a `CAAnimation` subclass.
    let ca: Retained<CAAnimation> = unsafe { Retained::cast_unchecked(animation) };
    layer.addAnimation_forKey(&ca, Some(&NSString::from_str(anim_key)));
}
