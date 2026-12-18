use super::primitives::{
    PresentationBlending, PresentationCollectionBehavior, PresentationColor, PresentationMaterial,
    PresentationState, PresentationWindowLevel,
};
use crate::standin_controls::StandInControl;
use crate::{Rect, Size};

/// Cubic-bezier control points for the stand-in flight curve
/// `CAMediaTimingFunction(0.33, 1.0, 0.68, 1.0)` (ADR-0047 Amendment).
pub const STANDIN_FLIGHT_EASING_CONTROL_POINTS: [f32; 4] = [0.33, 1.0, 0.68, 1.0];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInPresentationSpec {
    pub material: PresentationMaterial,
    pub blending: PresentationBlending,
    pub state: PresentationState,
    pub window_level: PresentationWindowLevel,
    pub has_shadow: bool,
    pub collection_behavior: PresentationCollectionBehavior,
    pub corner_radius: f64,
    pub icon_side_fraction: f64,
    pub icon_max_side: f64,
}

impl Default for StandInPresentationSpec {
    fn default() -> Self {
        Self {
            material: PresentationMaterial::HudWindow,
            blending: PresentationBlending::BehindWindow,
            state: PresentationState::Active,
            window_level: PresentationWindowLevel::Normal,
            has_shadow: true,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: false,
                full_screen_auxiliary: false,
            },
            corner_radius: 10.0,
            icon_side_fraction: 0.4,
            icon_max_side: 48.0,
        }
    }
}

/// Fraction of each band axis spent handing the band ramp over from its
/// opaque plateau to the exponential fade.
///
/// The plateau over the drawn control cluster is fully opaque: the snapshot's
/// baked-in traffic lights must not show through it at all. Beyond the plateau
/// the ramp eases down onto `band_veil_alpha * (1 - progress)^exponent`. The
/// hand-off is a smoothstep, whose slope is zero at both ends, so the plateau
/// and the fade meet without a visible edge. The plateau itself covers the
/// drawn control cluster (`standin_control_plateau_size`).
pub const BAND_VEIL_PLATEAU_TRANSITION: f64 = 0.12;

/// Number of stops every traffic-light sheen gradient carries.
///
/// The nine locations are the ones measured off the system's own rendering
/// (`/tmp/facts-158-traffic-lights.md` §2.4 and §3.3); the array length is
/// fixed so the Apple adapter can write the gradient layer without
/// allocating a variable-length stop list.
pub const STANDIN_SHEEN_STOP_COUNT: usize = 9;

/// One stop of a traffic-light's vertical sheen gradient.
///
/// `location` is a fraction of the button diameter measured from the top of
/// the circle (`0.0`) to its bottom (`1.0`), matching the measured profile in
/// `/tmp/facts-158-traffic-lights.md`. The colour carries its own alpha, so an
/// inactive light can be the measured near-white translucent layer rather
/// than an opaque grey approximating it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInSheenStop {
    pub location: f64,
    pub color: PresentationColor,
}

/// Product visual values for the stand-in controls drawn inside a Snapshot
/// Proxy stand-in and for the blur band that covers the lights baked into the
/// snapshot. Every geometry and colour token lives here; the Apple adapter maps
/// these values to AppKit primitives without inventing its own constants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInControlsPresentationSpec {
    pub enabled: bool,
    pub button_diameter: f64,
    /// Gap between two adjacent button edges, not their centres: the system
    /// lights are 12pt wide with 8pt between neighbours (20pt centre pitch).
    pub button_gap: f64,
    pub leading_inset: f64,
    pub button_hit_padding: f64,
    /// Side of the square a glyph is drawn in, centred on its button, in points.
    ///
    /// Estimated, not measured: the system would not render a hover glyph for a
    /// read-only probe, so this is the "about 6pt tall, about 1pt stroke"
    /// convention the ticket records as unverified. The symbol weight supplies
    /// the 1pt stroke; the adapter stretches the rasterised symbol into this
    /// square with its aspect ratio preserved.
    pub glyph_side: f64,
    /// Darkening applied to a held button, as a multiplier on every stop of its
    /// sheen gradient.
    pub button_pressed_darken_factor: f64,
    pub band_width: f64,
    pub band_height: f64,
    pub band_corner_radius: f64,
    /// Veil strength *outside* the opaque plateau. The plateau over the control
    /// cluster is a fixed product visual (fully opaque) and does not follow
    /// this value; only the fade past it does.
    pub band_veil_alpha: f64,
    pub band_fade_exponent: f64,
    /// Downscale factor applied to the sharp snapshot crop that fills the hover
    /// band overlay.
    pub band_snapshot_downscale: f64,
    /// Smallest downscale used for the band's snapshot crop.
    pub minimum_snapshot_downscale: f64,
    /// Resolution of the generated veil/ramp bitmap, in pixels.
    pub veil_bitmap_width: u32,
    pub veil_bitmap_height: u32,
    pub band_veil_color: PresentationColor,
    pub minimum_standin_width: f64,
    pub minimum_standin_height: f64,
    pub hover_fade_in_seconds: f64,
    pub hover_fade_out_seconds: f64,
    /// Thickness of the bright rim at the top and bottom of an inactive light,
    /// in points. The measured 0.5pt rim is already baked into the first,
    /// second, eighth, and ninth inactive stops below; this value records the
    /// measurement the stop locations were derived from.
    pub sheen_rim_width: f64,
    /// The system's inactive-window light: a near-white translucent layer whose
    /// alpha falls from 20% to 16% down the circle, with a roughly 0.5pt bright
    /// rim at both poles. Measured profile, sRGB plus alpha.
    pub inactive_sheen: [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT],
    /// The focused close button's measured sheen: `#F55044` core with the
    /// system's brighter poles.
    pub close_sheen: [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT],
    pub minimize_sheen: [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT],
    pub fullscreen_sheen: [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT],
    /// The flat grey a disabled control draws in every state.
    pub disabled_color: PresentationColor,
    /// Glyph tints. The system tints its template symbols per state; those
    /// values are unverified (no hover raster was reachable), so the focused
    /// buttons use dark variants of their own colour and the inactive light
    /// uses a mid grey, as the ticket directs.
    pub close_glyph_color: PresentationColor,
    pub minimize_glyph_color: PresentationColor,
    pub fullscreen_glyph_color: PresentationColor,
    pub inactive_glyph_color: PresentationColor,
}

impl Default for StandInControlsPresentationSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            button_diameter: 14.0,
            button_gap: 9.0,
            leading_inset: 9.0,
            button_hit_padding: 4.0,
            glyph_side: 6.0,
            button_pressed_darken_factor: 0.85,
            band_width: 120.0,
            band_height: 44.0,
            band_corner_radius: 10.0,
            band_veil_alpha: 0.85,
            band_fade_exponent: 1.2,
            band_snapshot_downscale: 14.0,
            minimum_snapshot_downscale: 2.0,
            veil_bitmap_width: 64,
            veil_bitmap_height: 24,
            band_veil_color: PresentationColor::Rgba(28, 28, 30, 255),
            minimum_standin_width: 84.0,
            minimum_standin_height: 36.0,
            hover_fade_in_seconds: 0.12,
            hover_fade_out_seconds: 0.18,
            sheen_rim_width: 0.5,
            inactive_sheen: inactive_sheen_stops(),
            close_sheen: close_sheen_stops(),
            minimize_sheen: minimize_sheen_stops(),
            fullscreen_sheen: fullscreen_sheen_stops(),
            disabled_color: PresentationColor::Rgba(140, 140, 143, 255),
            close_glyph_color: PresentationColor::Rgba(0x6E, 0x24, 0x1E, 0xFF),
            minimize_glyph_color: PresentationColor::Rgba(0x7A, 0x55, 0x00, 0xFF),
            fullscreen_glyph_color: PresentationColor::Rgba(0x00, 0x54, 0x00, 0xFF),
            inactive_glyph_color: PresentationColor::Rgba(0x4A, 0x4A, 0x4A, 0xFF),
        }
    }
}

impl StandInControlsPresentationSpec {
    pub fn from_config(config: &crate::config::StandInControlsConfig) -> Self {
        Self {
            enabled: config.enabled,
            ..Self::default()
        }
    }

    /// The measured sheen of one focused button.
    pub const fn focused_sheen(
        &self,
        control: StandInControl,
    ) -> [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT] {
        match control {
            StandInControl::Close => self.close_sheen,
            StandInControl::Minimize => self.minimize_sheen,
            StandInControl::Fullscreen => self.fullscreen_sheen,
        }
    }

    /// The sheen one button draws in the given state.
    ///
    /// Only a focused stand-in draws the system traffic-light gradients; a
    /// stand-in shown just because the pointer is over it draws the measured
    /// inactive near-white sheen on all three buttons. A held button darkens
    /// every stop of whichever gradient it would otherwise have, and a
    /// disabled control always draws the disabled grey flat.
    pub fn button_sheen(
        &self,
        control: StandInControl,
        focused: bool,
        enabled: bool,
        pressed: bool,
    ) -> [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT] {
        let base = if !enabled {
            self.disabled_sheen()
        } else if focused {
            self.focused_sheen(control)
        } else {
            self.inactive_sheen
        };
        if !pressed {
            return base;
        }
        let factor = self.button_pressed_darken_factor;
        base.map(|stop| StandInSheenStop {
            location: stop.location,
            color: darken(stop.color, factor),
        })
    }

    /// The tint the adapter gives a button's template symbol.
    ///
    /// An inactive light draws a mid grey glyph; a focused one darkens the
    /// symbol towards its own hue so the `×`/`−`/`+` read against the bright
    /// coloured circle. The exact system tints are unverified.
    pub const fn glyph_color(
        &self,
        control: StandInControl,
        enabled: bool,
        focused: bool,
    ) -> PresentationColor {
        if !enabled || !focused {
            return self.inactive_glyph_color;
        }
        match control {
            StandInControl::Close => self.close_glyph_color,
            StandInControl::Minimize => self.minimize_glyph_color,
            StandInControl::Fullscreen => self.fullscreen_glyph_color,
        }
    }

    /// The disabled grey stretched over the same locations as the measured
    /// profile, so a disabled button is a flat circle rather than a special
    /// case the adapter has to recognise.
    fn disabled_sheen(&self) -> [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT] {
        self.inactive_sheen.map(|stop| StandInSheenStop {
            location: stop.location,
            color: self.disabled_color,
        })
    }
}

/// Product visual tokens for the resident stand-in's distinction chrome:
/// a light dim veil, a fine dashed inner border, and a small `Preview` badge
/// pill at the top-right corner (Item 202, Scheme 1).
///
/// Every colour, opacity, line width, dash rhythm, inset, badge size and the
/// minimum stand-in size that hides the badge lives here; the Apple adapter
/// maps these values to Core Animation layers without inventing constants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInResidentChromeSpec {
    /// Light dimming laid over the whole sharp picture in Resident mode.
    pub dim_veil_color: PresentationColor,
    /// Inset of the dashed border from the stand-in bounds, in points.
    pub border_inset: f64,
    /// Stroke width of the dashed border, in points.
    pub border_width: f64,
    /// Dash / gap rhythm of the border, in points.
    pub border_dash_pattern: [f64; 2],
    pub border_color: PresentationColor,
    /// Text drawn in the top-right badge pill.
    pub badge_label: &'static str,
    /// Inset of the badge pill from the stand-in's top-right corner, in points.
    pub badge_inset: f64,
    /// Fixed badge pill size; the pill stays a compact capsule at any size.
    pub badge_size: Size,
    pub badge_bg_color: PresentationColor,
    pub badge_border_color: PresentationColor,
    pub badge_border_width: f64,
    pub badge_text_color: PresentationColor,
    pub badge_font_size: f64,
    /// Line-height multiplier used to vertically centre the badge label.
    pub badge_text_line_height_ratio: f64,
    /// The badge hides when the stand-in is smaller than either threshold.
    pub badge_min_standin_width: f64,
    pub badge_min_standin_height: f64,
}

impl Default for StandInResidentChromeSpec {
    fn default() -> Self {
        Self {
            dim_veil_color: PresentationColor::Rgba(18, 20, 24, 41),
            border_inset: 1.5,
            border_width: 1.5,
            border_dash_pattern: [6.0, 4.0],
            border_color: PresentationColor::Rgba(255, 255, 255, 140),
            badge_label: "Preview",
            badge_inset: 8.0,
            badge_size: Size::new(58.0, 22.0),
            badge_bg_color: PresentationColor::Rgba(24, 26, 30, 184),
            badge_border_color: PresentationColor::Rgba(255, 255, 255, 64),
            badge_border_width: 0.5,
            badge_text_color: PresentationColor::Rgba(255, 255, 255, 224),
            badge_font_size: 11.0,
            badge_text_line_height_ratio: 1.35,
            badge_min_standin_width: 120.0,
            badge_min_standin_height: 60.0,
        }
    }
}

/// Pure geometry of the resident chrome for one stand-in rect (top-left local
/// points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInResidentChromeLayout {
    /// The dashed border rectangle, inset from the stand-in bounds.
    pub border_rect: Rect,
    /// Corner radius of the dashed border.
    pub border_corner_radius: f64,
    /// The badge pill's frame, or `None` when the stand-in is below the
    /// configured minimum size.
    pub badge_frame: Option<Rect>,
    /// Corner radius of the badge pill (a full capsule).
    pub badge_corner_radius: f64,
}

/// Lay out the resident chrome for `standin` (top-left origin, local points)
/// and the stand-in's `corner_radius`.
pub fn standin_resident_chrome_layout(
    standin: Rect,
    corner_radius: f64,
    spec: &StandInResidentChromeSpec,
) -> StandInResidentChromeLayout {
    let inset = spec.border_inset;
    let border_rect = Rect::new(
        standin.origin.x + inset,
        standin.origin.y + inset,
        (standin.size.width - inset * 2.0).max(0.0),
        (standin.size.height - inset * 2.0).max(0.0),
    );
    let badge_fits = standin.size.width >= spec.badge_min_standin_width
        && standin.size.height >= spec.badge_min_standin_height;
    let badge_frame = badge_fits.then(|| {
        Rect::new(
            standin.origin.x + standin.size.width - spec.badge_inset - spec.badge_size.width,
            standin.origin.y + spec.badge_inset,
            spec.badge_size.width,
            spec.badge_size.height,
        )
    });
    StandInResidentChromeLayout {
        border_rect,
        border_corner_radius: (corner_radius - inset).max(0.0),
        badge_frame,
        badge_corner_radius: spec.badge_size.height / 2.0,
    }
}

fn darken(color: PresentationColor, factor: f64) -> PresentationColor {
    let (red, green, blue, alpha) = color.rgba8();
    PresentationColor::Rgba(
        (f64::from(red) * factor) as u8,
        (f64::from(green) * factor) as u8,
        (f64::from(blue) * factor) as u8,
        alpha,
    )
}

const fn stop(location: f64, color: PresentationColor) -> StandInSheenStop {
    StandInSheenStop { location, color }
}

/// Measured inactive (unfocused) light, `/tmp/facts-158-traffic-lights.md`
/// §3.3: near-white translucent fill plus a 0.5pt bright rim at both poles.
const fn inactive_sheen_stops() -> [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT] {
    [
        stop(0.000, PresentationColor::Rgba(187, 187, 187, 242)),
        stop(0.035, PresentationColor::Rgba(202, 202, 202, 135)),
        stop(0.071, PresentationColor::Rgba(245, 245, 245, 51)),
        stop(0.286, PresentationColor::Rgba(240, 240, 240, 52)),
        stop(0.500, PresentationColor::Rgba(235, 235, 235, 48)),
        stop(0.750, PresentationColor::Rgba(236, 236, 236, 42)),
        stop(0.929, PresentationColor::Rgba(237, 237, 237, 42)),
        stop(0.964, PresentationColor::Rgba(190, 190, 190, 130)),
        stop(1.000, PresentationColor::Rgba(179, 179, 179, 245)),
    ]
}

/// Measured focused close-button sheen, §2.4.
const fn close_sheen_stops() -> [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT] {
    [
        stop(0.000, PresentationColor::Rgba(0xFE, 0xC4, 0xB8, 0xFF)),
        stop(0.035, PresentationColor::Rgba(0xFF, 0x9B, 0x91, 0xFF)),
        stop(0.070, PresentationColor::Rgba(0xF8, 0x66, 0x5C, 0xFF)),
        stop(0.290, PresentationColor::Rgba(0xF5, 0x50, 0x44, 0xFF)),
        stop(0.500, PresentationColor::Rgba(0xF1, 0x65, 0x60, 0xFF)),
        stop(0.750, PresentationColor::Rgba(0xF0, 0x68, 0x61, 0xFF)),
        stop(0.930, PresentationColor::Rgba(0xEF, 0x65, 0x5F, 0xFF)),
        stop(0.965, PresentationColor::Rgba(0xFF, 0x97, 0x91, 0xFF)),
        stop(1.000, PresentationColor::Rgba(0xFE, 0xC2, 0xB9, 0xFF)),
    ]
}

/// Measured focused minimize-button sheen, §2.4.
const fn minimize_sheen_stops() -> [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT] {
    [
        stop(0.000, PresentationColor::Rgba(0xF7, 0xF5, 0x6B, 0xFF)),
        stop(0.035, PresentationColor::Rgba(0xFF, 0xDB, 0x45, 0xFF)),
        stop(0.070, PresentationColor::Rgba(0xFA, 0xB5, 0x00, 0xFF)),
        stop(0.290, PresentationColor::Rgba(0xFC, 0xB2, 0x00, 0xFF)),
        stop(0.500, PresentationColor::Rgba(0xFC, 0xC7, 0x00, 0xFF)),
        stop(0.750, PresentationColor::Rgba(0xFE, 0xCF, 0x30, 0xFF)),
        stop(0.930, PresentationColor::Rgba(0xFE, 0xCE, 0x29, 0xFF)),
        stop(0.965, PresentationColor::Rgba(0xFF, 0xF2, 0x56, 0xFF)),
        stop(1.000, PresentationColor::Rgba(0xF6, 0xF6, 0x7D, 0xFF)),
    ]
}

/// Measured focused fullscreen-button sheen, §2.4.
const fn fullscreen_sheen_stops() -> [StandInSheenStop; STANDIN_SHEEN_STOP_COUNT] {
    [
        stop(0.000, PresentationColor::Rgba(0xAF, 0xF8, 0x8E, 0xFF)),
        stop(0.035, PresentationColor::Rgba(0x7E, 0xF0, 0x63, 0xFF)),
        stop(0.070, PresentationColor::Rgba(0x4B, 0xC4, 0x25, 0xFF)),
        stop(0.290, PresentationColor::Rgba(0x00, 0xBC, 0x00, 0xFF)),
        stop(0.500, PresentationColor::Rgba(0x43, 0xC1, 0x1E, 0xFF)),
        stop(0.750, PresentationColor::Rgba(0x53, 0xC4, 0x3A, 0xFF)),
        stop(0.930, PresentationColor::Rgba(0x4E, 0xC2, 0x35, 0xFF)),
        stop(0.965, PresentationColor::Rgba(0x78, 0xEB, 0x66, 0xFF)),
        stop(1.000, PresentationColor::Rgba(0xA6, 0xF7, 0x8B, 0xFF)),
    ]
}
