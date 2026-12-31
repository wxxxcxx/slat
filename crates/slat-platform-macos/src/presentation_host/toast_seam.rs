//! Translation of the `Presentation` seam's Toast vocabulary into the
//! implementation package's domain presentation spec. Every value crosses
//! unchanged; only the crate vocabulary differs.

use slat_platform_api::legacy::{ToastLevel, ToastPresentationSpec, ToastText};
use slat_platform_api::{ToastColor, ToastEasing, ToastPosition, ToastSpec};

pub(super) fn domain_text(text: &slat_platform_api::ToastText) -> ToastText {
    let level = match text.level {
        slat_platform_api::ToastLevel::Info => ToastLevel::Info,
        slat_platform_api::ToastLevel::Success => ToastLevel::Success,
        slat_platform_api::ToastLevel::Warning => ToastLevel::Warning,
        slat_platform_api::ToastLevel::Error => ToastLevel::Error,
    };
    ToastText {
        primary: text.primary.clone(),
        secondary: text.secondary.clone(),
        level,
        duration_ms: text.duration_ms,
    }
}

fn domain_color(color: ToastColor) -> slat_platform_api::legacy::BackdropColor {
    use slat_platform_api::legacy::{BackdropColor, PresentationColor};
    match color {
        ToastColor::None => BackdropColor::None,
        ToastColor::White => BackdropColor::Semantic(PresentationColor::White),
        ToastColor::Label => BackdropColor::Semantic(PresentationColor::Label),
        ToastColor::Accent => BackdropColor::Semantic(PresentationColor::Accent),
        ToastColor::Rgba(r, g, b, a) => BackdropColor::Rgba(r, g, b, a),
    }
}

/// The complete implementation-side spec for one Toast: every semantic
/// paint value the daemon sent crosses unchanged, with no defaulted fields.
pub(super) fn domain_spec(spec: &ToastSpec) -> ToastPresentationSpec {
    use slat_platform_api::legacy::{ToastEasing as DomainEasing, ToastPosition as DomainPosition};
    let position = match spec.position {
        ToastPosition::TopLeft => DomainPosition::TopLeft,
        ToastPosition::TopCenter => DomainPosition::TopCenter,
        ToastPosition::TopRight => DomainPosition::TopRight,
        ToastPosition::Center => DomainPosition::Center,
        ToastPosition::BottomLeft => DomainPosition::BottomLeft,
        ToastPosition::BottomCenter => DomainPosition::BottomCenter,
        ToastPosition::BottomRight => DomainPosition::BottomRight,
    };
    let easing = match spec.easing {
        ToastEasing::Linear => DomainEasing::Linear,
        ToastEasing::EaseOut => DomainEasing::EaseOut,
    };
    ToastPresentationSpec {
        color: domain_color(spec.color),
        background: domain_color(spec.background),
        background_alpha: spec.background_alpha,
        corner_radius: spec.corner_radius,
        padding_x: spec.padding_x,
        padding_y: spec.padding_y,
        shadow: slat_platform_api::legacy::ToastShadowSpec {
            enabled: spec.shadow.enabled,
            opacity: spec.shadow.opacity,
            radius: spec.shadow.radius,
            offset_y: spec.shadow.offset_y,
        },
        stroke: slat_platform_api::legacy::ToastStrokeSpec {
            color: domain_color(spec.stroke.color),
            width: spec.stroke.width,
        },
        duration_ms: spec.duration_ms,
        fade_ms: spec.fade_ms,
        position,
        top_inset: spec.top_inset,
        edge_inset: spec.edge_inset,
        stack_gap: spec.stack_gap,
        font_size_ratio: spec.font_size_ratio,
        min_font_size: spec.min_font_size,
        line_height_ratio: spec.line_height_ratio,
        width_ratio: spec.width_ratio,
        easing,
    }
}
