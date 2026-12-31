//! Translation of domain Toast scenes and style into the semantic vocabulary
//! of the `Presentation` seam. Every paint value crosses unchanged; only the
//! crate vocabulary differs.

use slat_platform_api::legacy::{ToastPresentationSpec, ToastText};

/// Translate a domain Toast scene into the platform-neutral semantic text of
/// the `Presentation` seam. The copy, level and duration override cross
/// unchanged; only the vocabulary changes crate.
pub(super) fn api_toast_text(text: &ToastText) -> slat_platform_api::ToastText {
    let level = match text.level {
        slat_platform_api::legacy::ToastLevel::Info => slat_platform_api::ToastLevel::Info,
        slat_platform_api::legacy::ToastLevel::Success => slat_platform_api::ToastLevel::Success,
        slat_platform_api::legacy::ToastLevel::Warning => slat_platform_api::ToastLevel::Warning,
        slat_platform_api::legacy::ToastLevel::Error => slat_platform_api::ToastLevel::Error,
    };
    slat_platform_api::ToastText {
        primary: text.primary.clone(),
        secondary: text.secondary.clone(),
        level,
        duration_ms: text.duration_ms,
    }
}

/// Translate one semantic colour value of the Toast style.
fn api_toast_color(
    color: slat_platform_api::legacy::BackdropColor,
) -> slat_platform_api::ToastColor {
    use slat_platform_api::legacy::{BackdropColor, PresentationColor};
    match color {
        BackdropColor::None => slat_platform_api::ToastColor::None,
        BackdropColor::Semantic(PresentationColor::White) => slat_platform_api::ToastColor::White,
        BackdropColor::Semantic(PresentationColor::Label) => slat_platform_api::ToastColor::Label,
        BackdropColor::Semantic(PresentationColor::Accent) => slat_platform_api::ToastColor::Accent,
        BackdropColor::Semantic(PresentationColor::Rgba(r, g, b, a)) => {
            slat_platform_api::ToastColor::Rgba(r, g, b, a)
        }
        BackdropColor::Rgba(r, g, b, a) => slat_platform_api::ToastColor::Rgba(r, g, b, a),
    }
}

/// Translate a config-resolved `ToastPresentationSpec` into the complete
/// semantic spec of the `Presentation` seam. Every paint value crosses
/// unchanged; only the vocabulary changes crate.
pub(super) fn api_toast_spec(spec: &ToastPresentationSpec) -> slat_platform_api::ToastSpec {
    use slat_platform_api::legacy::{ToastEasing, ToastPosition};
    let position = match spec.position {
        ToastPosition::TopLeft => slat_platform_api::ToastPosition::TopLeft,
        ToastPosition::TopCenter => slat_platform_api::ToastPosition::TopCenter,
        ToastPosition::TopRight => slat_platform_api::ToastPosition::TopRight,
        ToastPosition::Center => slat_platform_api::ToastPosition::Center,
        ToastPosition::BottomLeft => slat_platform_api::ToastPosition::BottomLeft,
        ToastPosition::BottomCenter => slat_platform_api::ToastPosition::BottomCenter,
        ToastPosition::BottomRight => slat_platform_api::ToastPosition::BottomRight,
    };
    let easing = match spec.easing {
        ToastEasing::Linear => slat_platform_api::ToastEasing::Linear,
        ToastEasing::EaseOut => slat_platform_api::ToastEasing::EaseOut,
    };
    slat_platform_api::ToastSpec {
        color: api_toast_color(spec.color),
        background: api_toast_color(spec.background),
        background_alpha: spec.background_alpha,
        corner_radius: spec.corner_radius,
        padding_x: spec.padding_x,
        padding_y: spec.padding_y,
        shadow: slat_platform_api::ToastShadowSpec {
            enabled: spec.shadow.enabled,
            opacity: spec.shadow.opacity,
            radius: spec.shadow.radius,
            offset_y: spec.shadow.offset_y,
        },
        stroke: slat_platform_api::ToastStrokeSpec {
            color: api_toast_color(spec.stroke.color),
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
