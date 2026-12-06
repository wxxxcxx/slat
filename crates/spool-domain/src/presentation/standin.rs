use super::primitives::{
    PresentationBlending, PresentationCollectionBehavior, PresentationColor, PresentationMaterial,
    PresentationState, PresentationWindowLevel,
};
use crate::standin_controls::StandInControl;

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

/// Product visual values for the stand-in controls drawn inside a Snapshot
/// Proxy stand-in and for the blur band that covers the lights baked into the
/// snapshot. Every geometry and colour token lives here; the Apple adapter maps
/// these values to AppKit primitives without inventing its own constants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInControlsPresentationSpec {
    pub enabled: bool,
    pub blur: bool,
    /// Blur radius applied to the whole snapshot picture, in points (Item
    /// #159). `0` shows the decoded capture pixel for pixel.
    pub blur_radius: f64,
    pub button_diameter: f64,
    /// Gap between two adjacent button edges, not their centres: the system
    /// lights are 12pt wide with 8pt between neighbours (20pt centre pitch).
    pub button_gap: f64,
    pub leading_inset: f64,
    pub button_hit_padding: f64,
    /// How far a glyph is inset from its button edge, as a fraction of the
    /// button diameter.
    pub glyph_inset_fraction: f64,
    /// Darkening applied to a held button, as a multiplier on its colour.
    pub button_pressed_darken_factor: f64,
    pub band_width: f64,
    pub band_height: f64,
    pub band_corner_radius: f64,
    /// Veil strength *outside* the opaque plateau. The plateau over the control
    /// cluster is a fixed product visual (fully opaque) and does not follow
    /// this value; only the fade past it does.
    pub band_veil_alpha: f64,
    pub band_fade_exponent: f64,
    pub band_blur_downscale: f64,
    /// Smallest downscale used for the blurred copy; below this a stretched
    /// copy stops reading as blur.
    pub minimum_blur_downscale: f64,
    /// Resolution of the generated veil/ramp bitmap, in pixels.
    pub veil_bitmap_width: u32,
    pub veil_bitmap_height: u32,
    pub band_veil_color: PresentationColor,
    pub minimum_standin_width: f64,
    pub minimum_standin_height: f64,
    pub hover_fade_in_seconds: f64,
    pub hover_fade_out_seconds: f64,
    pub close_color: PresentationColor,
    pub minimize_color: PresentationColor,
    pub fullscreen_color: PresentationColor,
    /// The neutral grey a hovered, non-focused stand-in draws in place of all
    /// three colours (the system's inactive-window lights).
    pub inactive_color: PresentationColor,
    pub disabled_color: PresentationColor,
}

impl Default for StandInControlsPresentationSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            blur: true,
            blur_radius: crate::config::STANDIN_BLUR_RADIUS_DEFAULT,
            button_diameter: 14.0,
            button_gap: 9.0,
            leading_inset: 9.0,
            button_hit_padding: 4.0,
            glyph_inset_fraction: 0.25,
            button_pressed_darken_factor: 0.85,
            band_width: 120.0,
            band_height: 44.0,
            band_corner_radius: 10.0,
            band_veil_alpha: 0.85,
            band_fade_exponent: 1.2,
            band_blur_downscale: 14.0,
            minimum_blur_downscale: 2.0,
            veil_bitmap_width: 64,
            veil_bitmap_height: 24,
            band_veil_color: PresentationColor::Rgba(28, 28, 30, 255),
            minimum_standin_width: 84.0,
            minimum_standin_height: 36.0,
            hover_fade_in_seconds: 0.12,
            hover_fade_out_seconds: 0.18,
            close_color: PresentationColor::Rgba(0xF5, 0x50, 0x44, 0xFF),
            minimize_color: PresentationColor::Rgba(0xFC, 0xB2, 0x00, 0xFF),
            fullscreen_color: PresentationColor::Rgba(0x00, 0xBC, 0x00, 0xFF),
            // The measured inactive light is a near-white translucent layer that
            // varies from 20% to 16% alpha; this ticket approximates it with
            // one 18% value (the vertical gradient and the 0.5pt top/bottom
            // highlight are ticket 02). Over the opaque dark band it composites
            // to roughly #4B4C54, between the measured #505259 and #474850.
            inactive_color: PresentationColor::Rgba(240, 240, 240, 0x2E),
            disabled_color: PresentationColor::Rgba(140, 140, 143, 255),
        }
    }
}

impl StandInControlsPresentationSpec {
    pub fn from_config(config: &crate::config::StandInControlsConfig) -> Self {
        Self {
            enabled: config.enabled,
            blur: config.blur,
            blur_radius: config.blur_radius,
            ..Self::default()
        }
    }

    pub const fn color(&self, control: StandInControl) -> PresentationColor {
        match control {
            StandInControl::Close => self.close_color,
            StandInControl::Minimize => self.minimize_color,
            StandInControl::Fullscreen => self.fullscreen_color,
        }
    }

    /// The colour one button draws in the given state.
    ///
    /// Only a focused stand-in draws the system traffic-light colours; a
    /// stand-in shown just because the pointer is over it draws the inactive
    /// grey on all three buttons. A held button darkens whichever base it
    /// would otherwise have, and a disabled control always draws the disabled
    /// grey.
    pub fn button_color(
        &self,
        control: StandInControl,
        focused: bool,
        enabled: bool,
        pressed: bool,
    ) -> PresentationColor {
        if !enabled {
            return self.disabled_color;
        }
        let base = if focused {
            self.color(control)
        } else {
            self.inactive_color
        };
        if !pressed {
            return base;
        }
        let (red, green, blue, alpha) = base.rgba8();
        let factor = self.button_pressed_darken_factor;
        PresentationColor::Rgba(
            (f64::from(red) * factor) as u8,
            (f64::from(green) * factor) as u8,
            (f64::from(blue) * factor) as u8,
            alpha,
        )
    }
}
