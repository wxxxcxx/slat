//! Explicit translation from engine presentation values to AppKit objects.

use objc2_app_kit::{
    NSColor, NSFloatingWindowLevel, NSNormalWindowLevel, NSStatusWindowLevel,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSWindowCollectionBehavior, NSWindowLevel,
};
use spool_domain::{
    BackdropColor, BackdropPaint, PresentationBlending, PresentationCollectionBehavior,
    PresentationColor, PresentationMaterial, PresentationState, PresentationWindowLevel,
};

pub(crate) const fn material(value: PresentationMaterial) -> NSVisualEffectMaterial {
    match value {
        PresentationMaterial::HudWindow => NSVisualEffectMaterial::HUDWindow,
    }
}

pub(crate) const fn blending(value: PresentationBlending) -> NSVisualEffectBlendingMode {
    match value {
        PresentationBlending::BehindWindow => NSVisualEffectBlendingMode::BehindWindow,
        PresentationBlending::WithinWindow => NSVisualEffectBlendingMode::WithinWindow,
    }
}

pub(crate) const fn state(value: PresentationState) -> NSVisualEffectState {
    match value {
        PresentationState::Active => NSVisualEffectState::Active,
    }
}

pub(crate) fn color(value: PresentationColor) -> objc2::rc::Retained<NSColor> {
    match value {
        PresentationColor::White => NSColor::whiteColor(),
        PresentationColor::Label => NSColor::labelColor(),
        PresentationColor::Accent => NSColor::controlAccentColor(),
        PresentationColor::Rgba(red, green, blue, alpha) => {
            NSColor::colorWithSRGBRed_green_blue_alpha(
                f64::from(red) / 255.0,
                f64::from(green) / 255.0,
                f64::from(blue) / 255.0,
                f64::from(alpha) / 255.0,
            )
        }
    }
}

/// The fill of an optional backdrop paint: a configured colour, or clear
/// when the state paints no veil.
pub(crate) fn backdrop_fill(paint: Option<BackdropPaint>) -> objc2::rc::Retained<NSColor> {
    paint.map_or_else(NSColor::clearColor, backdrop_color)
}

/// Resolve one configured backdrop paint. Semantic colours keep the AppKit
/// dynamic colour (so `accent` follows the system) and take the style's alpha;
/// hex values are resolved in sRGB with their own alpha.
pub(crate) fn backdrop_color(paint: BackdropPaint) -> objc2::rc::Retained<NSColor> {
    match paint.color {
        BackdropColor::None => NSColor::clearColor(),
        BackdropColor::Semantic(value) => color(value).colorWithAlphaComponent(paint.alpha),
        BackdropColor::Rgba(red, green, blue, _) => NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(red) / 255.0,
            f64::from(green) / 255.0,
            f64::from(blue) / 255.0,
            paint.alpha,
        ),
    }
}

pub(crate) const fn window_level(value: PresentationWindowLevel) -> NSWindowLevel {
    match value {
        PresentationWindowLevel::Normal => NSNormalWindowLevel,
        PresentationWindowLevel::Floating => NSFloatingWindowLevel,
        PresentationWindowLevel::Status => NSStatusWindowLevel,
        PresentationWindowLevel::BelowNormal(offset) => {
            NSNormalWindowLevel - offset as NSWindowLevel
        }
    }
}

pub(crate) const fn behavior(value: PresentationCollectionBehavior) -> NSWindowCollectionBehavior {
    let mut raw = NSWindowCollectionBehavior::empty();
    if value.transient {
        raw = raw.union(NSWindowCollectionBehavior::Transient);
    }
    if value.ignores_cycle {
        raw = raw.union(NSWindowCollectionBehavior::IgnoresCycle);
    }
    if value.can_join_all_spaces {
        raw = raw.union(NSWindowCollectionBehavior::CanJoinAllSpaces);
    }
    if value.full_screen_auxiliary {
        raw = raw.union(NSWindowCollectionBehavior::FullScreenAuxiliary);
    }
    raw
}
