//! The Toast plate's visual constants and geometry helpers.
//!
//! The canonical semantic DTO lives in `slat-platform-api` (`ToastSpec` /
//! `ToastText`); this module keeps only the macOS implementation constants,
//! the Toast window policy, and the pure card geometry/timing helpers.

use super::primitives::{PresentationCollectionBehavior, PresentationWindowLevel};
use slat_platform_api::legacy::{Rect, Size};
use slat_platform_api::{ToastColor, ToastPosition, ToastSpec, ToastText};

/// The fade's length. The dwell in [`ToastSpec::duration_ms`]
/// ends first, then the card slides and fades out over this window.
pub const TOAST_FADE_DURATION_MS: u32 = 260;
/// Breathing room below the display's visible-frame top edge (menu bar / notch
/// bottom), in points.
pub const TOAST_TOP_INSET: f64 = 10.0;
/// Horizontal (and bottom) margin from the display's visible-frame edges, in
/// points.
pub const TOAST_EDGE_INSET: f64 = 16.0;
/// Vertical offset between stacked notification cards, in points (`0.0` = no
/// offset; every card anchors at the exact same spot).
pub const TOAST_STACK_GAP: f64 = 0.0;
/// Maximum simultaneous stacked notification cards on one display.
pub const TOAST_MAX_STACK: usize = 3;
/// Minimum notification card width, in points.
pub const TOAST_MIN_WIDTH: f64 = 180.0;
/// Maximum notification card width, in points.
pub const TOAST_MAX_WIDTH: f64 = 360.0;
/// Primary title font size, in points.
pub const TOAST_TITLE_FONT_SIZE: f64 = 14.0;
/// Secondary detail font size, in points.
pub const TOAST_DETAIL_FONT_SIZE: f64 = 12.0;
/// Single-line notification card height, in points.
pub const TOAST_SINGLE_LINE_HEIGHT: f64 = 48.0;
/// Two-line notification card height, in points.
pub const TOAST_TWO_LINE_HEIGHT: f64 = 62.0;
/// Circular icon badge diameter, in points.
pub const TOAST_ICON_BADGE_SIZE: f64 = 26.0;
/// Horizontal gap between the icon badge and the text stack, in points.
pub const TOAST_ICON_TEXT_GAP: f64 = 11.0;
/// Proportional font-size ratio kept for backwards-compatible spec fields.
pub const TOAST_FONT_SIZE_RATIO: f64 = 0.04;
/// Floor for proportional font sizing.
pub const TOAST_MIN_FONT_SIZE: f64 = 24.0;
/// Box height per point of font size.
pub const TOAST_LINE_HEIGHT_RATIO: f64 = 1.4;
/// Default text box width ratio.
pub const TOAST_WIDTH_RATIO: f64 = 0.4;
/// The toast notification card's corner radius, in points.
pub const TOAST_CORNER_RADIUS: f64 = 15.0;
/// Horizontal padding inside the notification card, in points.
pub const TOAST_PADDING_X: f64 = 16.0;
/// Vertical padding inside the notification card, in points.
pub const TOAST_PADDING_Y: f64 = 11.0;
/// Fallback plate background alpha for non-vibrancy layer rendering.
pub const TOAST_BACKGROUND_ALPHA: f64 = 0.78;
/// Default container shadow opacity.
pub const TOAST_SHADOW_OPACITY: f64 = 0.48;
/// Blur radius of the default container shadow, in points.
pub const TOAST_SHADOW_RADIUS: f64 = 22.0;
/// Downward offset of the default container shadow, in points.
pub const TOAST_SHADOW_OFFSET_Y: f64 = -8.0;
/// The default stroke width. Zero uses the subtle built-in hairline border.
pub const TOAST_STROKE_WIDTH_OFF: f64 = 0.0;
/// The stroke color used when the user only raises `stroke.width`.
pub const TOAST_STROKE_COLOR: ToastColor = ToastColor::White;
/// The shadow color every Toast casts.
pub const TOAST_SHADOW_COLOR: ToastColor = ToastColor::Rgba(0, 0, 0, 0xFF);
/// The slide-in's length, in milliseconds.
pub const TOAST_APPEAR_DURATION_MS: u32 = 180;
/// How far the notification card slides during appear/leave, in points.
pub const TOAST_SLIDE_TRAVEL: f64 = 14.0;
/// Slide distance ratio kept for backwards-compatible `slide_distance` callers.
pub const TOAST_SLIDE_DISTANCE_RATIO: f64 = 0.6;

/// The independent Toast window's policy: level, Space affinity and click
/// behaviour.
///
/// A Toast is no longer a member of any Space's Interaction Overlay
/// (`.scratch/toast-window/spec.md`). Each active display owns one resident
/// window with these values: `Floating` so it sits above ordinary windows,
/// transient / cycle-ignoring / all-Spaces / full-screen-auxiliary so it
/// follows the pointer across desktops, hides in Mission Control and may show
/// over another app's native full screen, and unconditional click-through so
/// a hint can never swallow a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToastWindowPresentationSpec {
    pub window_level: PresentationWindowLevel,
    pub collection_behavior: PresentationCollectionBehavior,
    pub ignores_mouse_events: bool,
}

impl Default for ToastWindowPresentationSpec {
    fn default() -> Self {
        Self {
            window_level: PresentationWindowLevel::Status,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: true,
                full_screen_auxiliary: true,
            },
            ignores_mouse_events: true,
        }
    }
}

/// Resolve the dwell duration in milliseconds for one concrete [`ToastText`]:
/// caller `duration_ms` wins; otherwise `level.min_default_duration_ms()`
/// floors the configured `duration_ms` so warnings/errors stay legible.
pub(crate) fn effective_duration_ms(spec: &ToastSpec, text: &ToastText) -> u32 {
    match text.duration_ms {
        Some(override_ms) => override_ms,
        None => spec.duration_ms.max(text.level.min_default_duration_ms()),
    }
}

/// Return a spec copy with `duration_ms` resolved for `text`.
pub(crate) fn resolved_for(spec: &ToastSpec, text: &ToastText) -> ToastSpec {
    ToastSpec {
        duration_ms: effective_duration_ms(spec, text),
        ..*spec
    }
}

/// The dwell in Core Animation's seconds unit.
pub(crate) fn duration_seconds(spec: &ToastSpec) -> f64 {
    f64::from(spec.duration_ms) / 1000.0
}

/// The fade in Core Animation's seconds unit.
pub(crate) fn fade_seconds(spec: &ToastSpec) -> f64 {
    f64::from(spec.fade_ms) / 1000.0
}

/// The slide-in in Core Animation's seconds unit.
pub(crate) fn appear_seconds(spec: &ToastSpec) -> f64 {
    if spec.duration_ms == 0 && spec.fade_ms == 0 {
        return 0.0;
    }
    f64::from(TOAST_APPEAR_DURATION_MS) / 1000.0
}

/// The slide-in plus the dwell plus the fade: the layer's whole lifetime.
pub(crate) fn lifetime_seconds(spec: &ToastSpec) -> f64 {
    appear_seconds(spec) + duration_seconds(spec) + fade_seconds(spec)
}

/// How far the container travels during the slide-in (and, mirrored, the
/// slide-out): a fraction of the container's own height. A zero-height
/// container has no distance to travel.
#[cfg(test)]
pub(crate) fn slide_distance(_spec: &ToastSpec, container_height: f64) -> f64 {
    container_height.max(0.0) * TOAST_SLIDE_DISTANCE_RATIO
}

/// The fraction of the lifetime the slide-in occupies.
pub(crate) fn appear_fraction(spec: &ToastSpec) -> f64 {
    let lifetime = lifetime_seconds(spec);
    if lifetime <= 0.0 {
        return 0.0;
    }
    (appear_seconds(spec) / lifetime).clamp(0.0, 1.0)
}

/// The fraction of the lifetime spent at full opacity: the landing after the
/// slide-in plus the dwell. Zero-length lifetimes have no hold.
pub(crate) fn hold_fraction(spec: &ToastSpec) -> f64 {
    let lifetime = lifetime_seconds(spec);
    if lifetime <= 0.0 {
        return 0.0;
    }
    ((appear_seconds(spec) + duration_seconds(spec)) / lifetime).clamp(0.0, 1.0)
}

/// The font size for one display: proportional to the visible frame's height,
/// floored so a short frame never renders unreadable text.
#[cfg(test)]
pub(crate) fn font_size(spec: &ToastSpec, visible_frame: Rect) -> f64 {
    (visible_frame.size.height * spec.font_size_ratio).max(spec.min_font_size)
}

/// Compact notification card size fitted to `text`, clamped to
/// `[TOAST_MIN_WIDTH, TOAST_MAX_WIDTH]`.
pub(crate) fn card_size(spec: &ToastSpec, text: &ToastText) -> Size {
    let estimate_line = |line: &str, font_pt: f64| -> f64 {
        line.chars()
            .map(|ch| {
                if ch.is_ascii() {
                    font_pt * 0.62
                } else {
                    font_pt * 1.05
                }
            })
            .sum()
    };
    let primary_w = estimate_line(&text.primary, TOAST_TITLE_FONT_SIZE);
    let secondary_w = text
        .secondary
        .as_deref()
        .map_or(0.0, |line| estimate_line(line, TOAST_DETAIL_FONT_SIZE));
    let text_w = primary_w.max(secondary_w);
    let width = (2.0 * spec.padding_x + TOAST_ICON_BADGE_SIZE + TOAST_ICON_TEXT_GAP + text_w)
        .clamp(TOAST_MIN_WIDTH, TOAST_MAX_WIDTH);
    let height = if text.secondary.is_some() {
        TOAST_TWO_LINE_HEIGHT
    } else {
        TOAST_SINGLE_LINE_HEIGHT
    };
    Size::new(width, height)
}

/// Vertical offset for the `depth`-th overlapping card (`0` = base card;
/// each newer card overlaps on top of the previous one by `stack_gap`
/// instead of forming a non-overlapping column).
pub(crate) fn stack_offset_for(spec: &ToastSpec, depth: usize) -> f64 {
    (depth as f64) * spec.stack_gap
}

/// Place a notification card of `size` inside `visible_frame` according to
/// [`ToastSpec::position`] and `stack_offset` (vertical offset for stacked
/// cards away from the anchored edge), in engine coordinates (global
/// top-left).
pub(crate) fn toast_rect_for(
    spec: &ToastSpec,
    visible_frame: Rect,
    size: Size,
    stack_offset: f64,
) -> Rect {
    let width = size.width.min(visible_frame.size.width.max(0.0));
    let height = size.height;
    let x = match spec.position {
        ToastPosition::TopLeft | ToastPosition::BottomLeft => {
            visible_frame.origin.x + spec.edge_inset
        }
        ToastPosition::TopCenter | ToastPosition::Center | ToastPosition::BottomCenter => {
            visible_frame.origin.x + (visible_frame.size.width - width) / 2.0
        }
        ToastPosition::TopRight | ToastPosition::BottomRight => {
            visible_frame.origin.x + visible_frame.size.width - spec.edge_inset - width
        }
    };
    let y = if spec.position.is_top() {
        visible_frame.origin.y + spec.top_inset + stack_offset
    } else if spec.position.is_bottom() {
        visible_frame.origin.y + visible_frame.size.height - spec.edge_inset - height - stack_offset
    } else {
        visible_frame.origin.y + (visible_frame.size.height - height) / 2.0 + stack_offset
    };
    Rect::new(x, y, width, height)
}

/// Default single-card container plate, in engine coordinates (global
/// top-left).
#[cfg(test)]
pub(crate) fn toast_rect(spec: &ToastSpec, visible_frame: Rect) -> Rect {
    toast_rect_for(
        spec,
        visible_frame,
        card_size(spec, &ToastText::new("")),
        0.0,
    )
}
