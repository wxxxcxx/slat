//! The Toast plate's style and timing values.
//!
//! Every number the platform paints with lives here: the plate's radius,
//! padding, background, text colour, shadow and stroke, plus the slide-in
//! travel. [`ToastPresentationSpec`] is the one struct those values resolve
//! into; the platform maps it to `CALayer` primitives without inventing any of
//! its own.

use super::primitives::{PresentationCollectionBehavior, PresentationWindowLevel};
use slat_platform_api::ToastText;
use slat_platform_api::legacy::{
    BackdropColor, PresentationColor, Rect, Size, TOAST_DEFAULT_DURATION_MS, ToastConfig,
    ToastPosition,
};

/// Easing curve for the Toast's fade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastEasing {
    Linear,
    EaseOut,
}

/// The fade's length. The dwell in [`ToastPresentationSpec::duration_ms`]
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
pub const TOAST_STROKE_COLOR: BackdropColor = BackdropColor::Semantic(PresentationColor::White);
/// The shadow color every Toast casts.
pub const TOAST_SHADOW_COLOR: BackdropColor = BackdropColor::Rgba(0, 0, 0, 0xFF);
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

/// The container's shadow: one block, whether the plate floats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastShadowSpec {
    /// `false` paints no shadow at all.
    pub enabled: bool,
    /// `shadowOpacity`; `0.0` is invisible even when `enabled`.
    pub opacity: f64,
    /// `shadowRadius`, in points.
    pub radius: f64,
    /// `shadowOffset.height`, in points. Positive falls downward on screen.
    pub offset_y: f64,
}

impl Default for ToastShadowSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: TOAST_SHADOW_OPACITY,
            radius: TOAST_SHADOW_RADIUS,
            offset_y: TOAST_SHADOW_OFFSET_Y,
        }
    }
}

/// The container's border. Width [`TOAST_STROKE_WIDTH_OFF`] (the default) paints
/// no border; the color is then unused.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastStrokeSpec {
    pub color: BackdropColor,
    pub width: f64,
}

impl Default for ToastStrokeSpec {
    fn default() -> Self {
        Self {
            color: TOAST_STROKE_COLOR,
            width: TOAST_STROKE_WIDTH_OFF,
        }
    }
}

/// One declarative Toast request: what it looks like and how long it stays.
///
/// The daemon decides *whether* a Toast is owed and what it says; this spec
/// decides *how* it looks. The platform presenter owns nothing but the
/// enumeration → AppKit mapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastPresentationSpec {
    /// The text colour.
    pub color: BackdropColor,
    /// The container plate's colour. `background_alpha` is the painted alpha
    /// for both semantic and `#RRGGBBAA` colours.
    pub background: BackdropColor,
    /// The plate's painted alpha.
    pub background_alpha: f64,
    /// The plate's corner radius, in points.
    pub corner_radius: f64,
    /// Horizontal padding from the plate edge to the text box, in points.
    pub padding_x: f64,
    /// Vertical padding from the plate edge to the text box, in points.
    pub padding_y: f64,
    /// The plate's shadow.
    pub shadow: ToastShadowSpec,
    /// The plate's border; width zero means no border.
    pub stroke: ToastStrokeSpec,
    /// How long the text stays fully opaque, in milliseconds.
    pub duration_ms: u32,
    /// How long the fade takes, in milliseconds. Zero removes the card the
    /// moment the dwell ends.
    pub fade_ms: u32,
    /// Where the notification card anchors inside the display's visible frame.
    pub position: ToastPosition,
    /// The offset from the visible frame's top edge.
    pub top_inset: f64,
    /// Margin from the left/right/bottom edges of the visible frame.
    pub edge_inset: f64,
    /// Small vertical overlap offset between stacked notification cards.
    pub stack_gap: f64,
    /// The font size as a fraction of the visible frame's height.
    pub font_size_ratio: f64,
    /// The floor for the proportional font size.
    pub min_font_size: f64,
    /// The text box's height per point of font size.
    pub line_height_ratio: f64,
    /// The text box's width as a fraction of the visible frame's width.
    pub width_ratio: f64,
    /// The fade's easing curve, so the platform never invents a timing
    /// function of its own.
    pub easing: ToastEasing,
}

impl Default for ToastPresentationSpec {
    fn default() -> Self {
        Self {
            color: BackdropColor::Semantic(PresentationColor::White),
            background: BackdropColor::Rgba(0, 0, 0, 0xFF),
            background_alpha: TOAST_BACKGROUND_ALPHA,
            corner_radius: TOAST_CORNER_RADIUS,
            padding_x: TOAST_PADDING_X,
            padding_y: TOAST_PADDING_Y,
            shadow: ToastShadowSpec::default(),
            stroke: ToastStrokeSpec::default(),
            duration_ms: TOAST_DEFAULT_DURATION_MS,
            fade_ms: TOAST_FADE_DURATION_MS,
            position: ToastPosition::Center,
            top_inset: TOAST_TOP_INSET,
            edge_inset: TOAST_EDGE_INSET,
            stack_gap: TOAST_STACK_GAP,
            font_size_ratio: TOAST_FONT_SIZE_RATIO,
            min_font_size: TOAST_MIN_FONT_SIZE,
            line_height_ratio: TOAST_LINE_HEIGHT_RATIO,
            width_ratio: TOAST_WIDTH_RATIO,
            easing: ToastEasing::EaseOut,
        }
    }
}

impl ToastPresentationSpec {
    /// Resolve the configured Toast into a presentation spec.
    ///
    /// `None` means "draw nothing": `toast.enabled` is off. The config owns
    /// `durationMs`, the shadow switch and the stroke (plus the position, which
    /// has one legal value); every geometric value stays a built-in default so
    /// a user cannot turn the Toast into a full-screen billboard.
    pub fn from_config(config: &ToastConfig) -> Option<Self> {
        config.enabled.then(|| Self {
            duration_ms: config.duration_ms,
            position: config.position,
            shadow: ToastShadowSpec {
                enabled: config.shadow,
                ..ToastShadowSpec::default()
            },
            stroke: ToastStrokeSpec {
                color: config.stroke.color,
                width: config.stroke.width,
            },
            ..Self::default()
        })
    }

    /// Resolve the dwell duration in milliseconds for one concrete [`ToastText`]:
    /// caller `duration_ms` wins; otherwise `level.min_default_duration_ms()`
    /// floors the configured `duration_ms` so warnings/errors stay legible.
    pub fn effective_duration_ms(&self, text: &ToastText) -> u32 {
        match text.duration_ms {
            Some(override_ms) => override_ms,
            None => self.duration_ms.max(text.level.min_default_duration_ms()),
        }
    }

    /// Return a spec copy with `duration_ms` resolved for `text`.
    pub fn resolved_for(&self, text: &ToastText) -> Self {
        Self {
            duration_ms: self.effective_duration_ms(text),
            ..*self
        }
    }

    /// The dwell in Core Animation's seconds unit.
    pub fn duration_seconds(&self) -> f64 {
        f64::from(self.duration_ms) / 1000.0
    }

    /// The fade in Core Animation's seconds unit.
    pub fn fade_seconds(&self) -> f64 {
        f64::from(self.fade_ms) / 1000.0
    }

    /// The slide-in in Core Animation's seconds unit.
    pub fn appear_seconds(&self) -> f64 {
        if self.duration_ms == 0 && self.fade_ms == 0 {
            return 0.0;
        }
        f64::from(TOAST_APPEAR_DURATION_MS) / 1000.0
    }

    /// The slide-in plus the dwell plus the fade: the layer's whole lifetime.
    pub fn lifetime_seconds(&self) -> f64 {
        self.appear_seconds() + self.duration_seconds() + self.fade_seconds()
    }

    /// How far the container travels during the slide-in (and, mirrored, the
    /// slide-out): a fraction of the container's own height. A zero-height
    /// container has no distance to travel.
    pub fn slide_distance(&self, container_height: f64) -> f64 {
        container_height.max(0.0) * TOAST_SLIDE_DISTANCE_RATIO
    }

    /// The fraction of the lifetime the slide-in occupies.
    pub fn appear_fraction(&self) -> f64 {
        let lifetime = self.lifetime_seconds();
        if lifetime <= 0.0 {
            return 0.0;
        }
        (self.appear_seconds() / lifetime).clamp(0.0, 1.0)
    }

    /// The fraction of the lifetime spent at full opacity: the landing after
    /// the slide-in plus the dwell. Zero-length lifetimes have no hold.
    pub fn hold_fraction(&self) -> f64 {
        let lifetime = self.lifetime_seconds();
        if lifetime <= 0.0 {
            return 0.0;
        }
        ((self.appear_seconds() + self.duration_seconds()) / lifetime).clamp(0.0, 1.0)
    }

    /// The font size for one display: proportional to the visible frame's
    /// height, floored so a short frame never renders unreadable text.
    pub fn font_size(&self, visible_frame: Rect) -> f64 {
        (visible_frame.size.height * self.font_size_ratio).max(self.min_font_size)
    }

    /// Compact notification card size fitted to `text`, clamped to
    /// `[TOAST_MIN_WIDTH, TOAST_MAX_WIDTH]`.
    pub fn card_size(&self, text: &ToastText) -> Size {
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
        let width = (2.0 * self.padding_x + TOAST_ICON_BADGE_SIZE + TOAST_ICON_TEXT_GAP + text_w)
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
    pub fn stack_offset_for(&self, depth: usize) -> f64 {
        (depth as f64) * self.stack_gap
    }

    /// Place a notification card of `size` inside `visible_frame` according to
    /// [`Self::position`] and `stack_offset` (vertical offset for stacked cards
    /// away from the anchored edge), in engine coordinates (global top-left).
    pub fn toast_rect_for(&self, visible_frame: Rect, size: Size, stack_offset: f64) -> Rect {
        let width = size.width.min(visible_frame.size.width.max(0.0));
        let height = size.height;
        let x = match self.position {
            ToastPosition::TopLeft | ToastPosition::BottomLeft => {
                visible_frame.origin.x + self.edge_inset
            }
            ToastPosition::TopCenter | ToastPosition::Center | ToastPosition::BottomCenter => {
                visible_frame.origin.x + (visible_frame.size.width - width) / 2.0
            }
            ToastPosition::TopRight | ToastPosition::BottomRight => {
                visible_frame.origin.x + visible_frame.size.width - self.edge_inset - width
            }
        };
        let y = if self.position.is_top() {
            visible_frame.origin.y + self.top_inset + stack_offset
        } else if self.position.is_bottom() {
            visible_frame.origin.y + visible_frame.size.height
                - self.edge_inset
                - height
                - stack_offset
        } else {
            visible_frame.origin.y + (visible_frame.size.height - height) / 2.0 + stack_offset
        };
        Rect::new(x, y, width, height)
    }

    /// Default single-card container plate, in engine coordinates (global
    /// top-left).
    pub fn toast_rect(&self, visible_frame: Rect) -> Rect {
        self.toast_rect_for(visible_frame, self.card_size(&ToastText::new("")), 0.0)
    }
}

/// The complete implementation-side spec for one Toast: every semantic
/// paint value the daemon sent crosses unchanged, with no defaulted fields.
pub(crate) fn from_semantic(spec: &slat_platform_api::ToastSpec) -> ToastPresentationSpec {
    use slat_platform_api::ToastColor as SemanticColor;
    use slat_platform_api::ToastPosition as SemanticPosition;
    fn color(value: SemanticColor) -> BackdropColor {
        use slat_platform_api::legacy::PresentationColor;
        match value {
            SemanticColor::None => BackdropColor::None,
            SemanticColor::White => BackdropColor::Semantic(PresentationColor::White),
            SemanticColor::Label => BackdropColor::Semantic(PresentationColor::Label),
            SemanticColor::Accent => BackdropColor::Semantic(PresentationColor::Accent),
            SemanticColor::Rgba(r, g, b, a) => BackdropColor::Rgba(r, g, b, a),
        }
    }
    let position = match spec.position {
        SemanticPosition::TopLeft => ToastPosition::TopLeft,
        SemanticPosition::TopCenter => ToastPosition::TopCenter,
        SemanticPosition::TopRight => ToastPosition::TopRight,
        SemanticPosition::Center => ToastPosition::Center,
        SemanticPosition::BottomLeft => ToastPosition::BottomLeft,
        SemanticPosition::BottomCenter => ToastPosition::BottomCenter,
        SemanticPosition::BottomRight => ToastPosition::BottomRight,
    };
    let easing = match spec.easing {
        slat_platform_api::ToastEasing::Linear => ToastEasing::Linear,
        slat_platform_api::ToastEasing::EaseOut => ToastEasing::EaseOut,
    };
    ToastPresentationSpec {
        color: color(spec.color),
        background: color(spec.background),
        background_alpha: spec.background_alpha,
        corner_radius: spec.corner_radius,
        padding_x: spec.padding_x,
        padding_y: spec.padding_y,
        shadow: crate::presentation_specs::ToastShadowSpec {
            enabled: spec.shadow.enabled,
            opacity: spec.shadow.opacity,
            radius: spec.shadow.radius,
            offset_y: spec.shadow.offset_y,
        },
        stroke: crate::presentation_specs::ToastStrokeSpec {
            color: color(spec.stroke.color),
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
