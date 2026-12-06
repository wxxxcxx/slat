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
    pub button_gap: f64,
    pub leading_inset: f64,
    pub top_inset: f64,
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
    pub menu_open_delay_seconds: f64,
    pub menu_width: f64,
    pub menu_item_height: f64,
    pub menu_offset: f64,
    /// The Control Menu panel is a child borderless non-activating panel with
    /// a frosted background, the same family as the blur band.
    pub menu_material: PresentationMaterial,
    pub menu_blending: PresentationBlending,
    pub menu_effect_state: PresentationState,
    pub menu_window_level: PresentationWindowLevel,
    pub menu_collection_behavior: PresentationCollectionBehavior,
    pub menu_corner_radius: f64,
    pub menu_text_color: PresentationColor,
    pub menu_text_inset: f64,
    pub menu_font_size: f64,
    /// Row tint under the pointer.
    pub menu_highlight_color: PresentationColor,
    /// Row tint while the row is held down.
    pub menu_pressed_color: PresentationColor,
    pub close_color: PresentationColor,
    pub minimize_color: PresentationColor,
    pub fullscreen_color: PresentationColor,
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
            top_inset: 9.0,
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
            menu_open_delay_seconds: 0.32,
            menu_width: 180.0,
            menu_item_height: 24.0,
            menu_offset: 4.0,
            menu_material: PresentationMaterial::HudWindow,
            menu_blending: PresentationBlending::WithinWindow,
            menu_effect_state: PresentationState::Active,
            menu_window_level: PresentationWindowLevel::Floating,
            menu_collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: false,
            },
            menu_corner_radius: 8.0,
            menu_text_color: PresentationColor::White,
            menu_text_inset: 10.0,
            menu_font_size: 13.0,
            menu_highlight_color: PresentationColor::Rgba(0xFF, 0xFF, 0xFF, 0x24),
            menu_pressed_color: PresentationColor::Rgba(0xFF, 0xFF, 0xFF, 0x3A),
            close_color: PresentationColor::Rgba(0xFF, 0x5F, 0x57, 0xFF),
            minimize_color: PresentationColor::Rgba(0xFE, 0xBC, 0x2E, 0xFF),
            fullscreen_color: PresentationColor::Rgba(0x28, 0xC8, 0x40, 0xFF),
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
}
