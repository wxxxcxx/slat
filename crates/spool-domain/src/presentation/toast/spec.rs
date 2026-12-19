//! The Toast plate's style and timing values.
//!
//! Every number the platform paints with lives here: the plate's radius,
//! padding, background, text colour, shadow and stroke, plus the slide-in
//! travel. [`ToastPresentationSpec`] is the one struct those values resolve
//! into; the platform maps it to `CALayer` primitives without inventing any of
//! its own.

use super::super::backdrop::BackdropColor;
use super::super::primitives::{
    PresentationCollectionBehavior, PresentationColor, PresentationWindowLevel,
};
use crate::{Rect, TOAST_DEFAULT_DURATION_MS, ToastConfig};

/// Easing curve for the Toast's fade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastEasing {
    Linear,
    EaseOut,
}

/// The fade's length. The dwell in [`ToastPresentationSpec::duration_ms`]
/// ends first, then the text fades over this window.
pub const TOAST_FADE_DURATION_MS: u32 = 300;
/// How far the text sits below the display's visible-frame top edge, in points.
pub const TOAST_TOP_INSET: f64 = 64.0;
/// The font size as a fraction of the visible frame's height, so a 4K display
/// reads the same as a 1080p one instead of shrinking into a whisper.
pub const TOAST_FONT_SIZE_RATIO: f64 = 0.04;
/// The floor for very short visible frames: proportional sizing must never
/// produce an unreadable line.
pub const TOAST_MIN_FONT_SIZE: f64 = 24.0;
/// The box's height per point of font size. Sized for the single-line case the
/// ticket ships; the secondary line (ticket 02's scenes) reuses the same box.
pub const TOAST_LINE_HEIGHT_RATIO: f64 = 1.4;
/// The text box's width as a fraction of the visible frame's width. The box is
/// centred, so there is room for a long display name without clipping.
pub const TOAST_WIDTH_RATIO: f64 = 0.4;
/// The toast container's corner radius, in points. The block reads as one
/// rounded plate; the text inside never touches the corners.
pub const TOAST_CORNER_RADIUS: f64 = 12.0;
/// Horizontal padding between the container's edge and the text box, in
/// points.
pub const TOAST_PADDING_X: f64 = 24.0;
/// Vertical padding above and below the text box, in points. Together with
/// [`TOAST_LINE_HEIGHT_RATIO`] this is the container's height.
pub const TOAST_PADDING_Y: f64 = 12.0;
/// The container background's alpha when the color is semantic. The plate has
/// to read as solid over arbitrary wallpaper without becoming a black hole.
pub const TOAST_BACKGROUND_ALPHA: f64 = 0.72;
/// How intense the default container shadow's blur is. `0.0` disables the
/// shadow without touching the `enabled` switch.
pub const TOAST_SHADOW_OPACITY: f64 = 0.35;
/// Blur radius of the default container shadow, in points.
pub const TOAST_SHADOW_RADIUS: f64 = 12.0;
/// Downward offset of the default container shadow, in points. A Toast sits
/// near the top edge, so the shadow only ever falls inside the display.
pub const TOAST_SHADOW_OFFSET_Y: f64 = 2.0;
/// The default stroke width. Zero paints no border: the stroke is opt-in.
pub const TOAST_STROKE_WIDTH_OFF: f64 = 0.0;
/// The stroke color used when the user only raises `stroke.width`.
pub const TOAST_STROKE_COLOR: BackdropColor = BackdropColor::Semantic(PresentationColor::White);
/// The shadow color every Toast casts. The plate sits on arbitrary wallpaper,
/// so the shadow is neutral black and only its opacity is style.
pub const TOAST_SHADOW_COLOR: BackdropColor = BackdropColor::Rgba(0, 0, 0, 0xFF);
/// The slide-in's length. The container travels down into place while it
/// fades in; the dwell starts once it lands.
pub const TOAST_APPEAR_DURATION_MS: u32 = 180;
/// How far the container travels, as a fraction of its own height: the
/// slide-in comes from above by this much, the slide-out leaves upward by
/// the same amount.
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
            window_level: PresentationWindowLevel::Floating,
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
    /// How long the fade takes, in milliseconds. Zero removes the text the
    /// moment the dwell ends.
    pub fade_ms: u32,
    /// The offset from the visible frame's top edge.
    pub top_inset: f64,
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
            top_inset: TOAST_TOP_INSET,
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

    /// The container plate, in engine coordinates (global top-left).
    ///
    /// Horizontally centred on the visible frame, `top_inset` below its top
    /// edge. The plate is the text box plus [`Self::padding_x`] and
    /// [`Self::padding_y`]; the animation's travel distance derives from its
    /// height. The rectangle is pure geometry; the layer frame goes through the
    /// panel's own conversion funnel afterwards.
    pub fn toast_rect(&self, visible_frame: Rect) -> Rect {
        let font_size = self.font_size(visible_frame);
        let width = visible_frame.size.width * self.width_ratio;
        Rect::new(
            visible_frame.origin.x + (visible_frame.size.width - width) / 2.0,
            visible_frame.origin.y + self.top_inset,
            width,
            font_size * self.line_height_ratio + 2.0 * self.padding_y,
        )
    }
}
