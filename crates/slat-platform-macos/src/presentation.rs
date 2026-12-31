//! Explicit translation from engine presentation values to AppKit objects.

use crate::presentation_specs::{
    BackdropPaint, PresentationBlending, PresentationCollectionBehavior, PresentationMaterial,
    PresentationState, PresentationWindowLevel,
};
use objc2_app_kit::{
    NSColor, NSFloatingWindowLevel, NSNormalWindowLevel, NSStatusWindowLevel,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSWindowCollectionBehavior, NSWindowLevel,
};
use slat_core::WindowId;
use slat_platform_api::PlatformWindow;
use slat_platform_api::legacy::{BackdropColor, PresentationColor};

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

/// Resolve a canonical semantic Toast colour to AppKit with the caller's
/// painted alpha. Explicit RGBA channels keep their own colour; alpha comes
/// from the spec field that selected this paint, matching the legacy path.
pub(crate) fn toast_color(
    value: slat_platform_api::ToastColor,
    alpha: f64,
) -> objc2::rc::Retained<NSColor> {
    use slat_platform_api::ToastColor;
    match value {
        ToastColor::None => NSColor::clearColor(),
        ToastColor::White => color(PresentationColor::White).colorWithAlphaComponent(alpha),
        ToastColor::Label => color(PresentationColor::Label).colorWithAlphaComponent(alpha),
        ToastColor::Accent => color(PresentationColor::Accent).colorWithAlphaComponent(alpha),
        ToastColor::Rgba(red, green, blue, _) => NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(red) / 255.0,
            f64::from(green) / 255.0,
            f64::from(blue) / 255.0,
            alpha,
        ),
    }
}

/// Presentation-side adapter that gives `MacosPlatform` a stand-in carrier
/// without making the primitive module depend on presentation types.
///
/// It drives the same shared `StandInHostPort` instance the daemon converges
/// with, so the implementation package owns one stand-in host/presenter path.
pub(crate) struct StandInProxyCarrier {
    host: std::rc::Rc<std::cell::RefCell<Box<dyn slat_platform_api::StandInHostPort>>>,
}

impl StandInProxyCarrier {
    pub(crate) fn with_host(
        host: std::rc::Rc<std::cell::RefCell<Box<dyn slat_platform_api::StandInHostPort>>>,
    ) -> Self {
        Self { host }
    }

    fn logical(window: PlatformWindow) -> Option<slat_platform_api::legacy::LogicalWindowId> {
        u32::try_from(window.raw())
            .ok()
            .map(WindowId)
            .map(crate::identity_bridge::legacy_surface_to_logical)
    }
}

impl crate::platform::ProxyCarrier for StandInProxyCarrier {
    fn present_proxy(
        &mut self,
        window: PlatformWindow,
        frame: slat_core::Rect,
        already_presented: bool,
    ) -> bool {
        let Some(logical) = Self::logical(window) else {
            return false;
        };
        let mut host = self.host.borrow_mut();
        if already_presented {
            host.set_stand_in_frame(logical, frame)
        } else {
            host.present(
                logical,
                frame,
                slat_platform_api::StandInContent::Snapshot(None),
            );
            true
        }
    }

    fn dismiss_proxy(&mut self, window: PlatformWindow) {
        if let Some(logical) = Self::logical(window) {
            self.host.borrow_mut().dismiss(logical);
        }
    }

    fn drain_control_actions(
        &mut self,
    ) -> Vec<(PlatformWindow, slat_platform_api::StandInControlAction)> {
        let actions = self.host.borrow_mut().take_control_actions();
        actions
            .into_iter()
            .map(|(logical, action)| (PlatformWindow::from_raw_parts(logical.0, 0), action))
            .collect()
    }
}
