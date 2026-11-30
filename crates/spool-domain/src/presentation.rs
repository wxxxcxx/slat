//! Product presentation values consumed by generic Apple window adapters.
//!
//! AppKit objects stay in `spool-platform`; visual choices such as material,
//! color, level, and proportions live here as explicit engine-owned specs.

use crate::standin_controls::StandInControl;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationMaterial {
    HudWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationBlending {
    BehindWindow,
    WithinWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationState {
    Active,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationColor {
    White,
    Label,
    Accent,
    /// An explicit sRGB colour with its own alpha.
    Rgba(u8, u8, u8, u8),
}

impl PresentationColor {
    /// Resolve to sRGB bytes. The semantic system colours use their standard
    /// light-appearance values; the only consumer is the raster veil, which
    /// needs pixels rather than an AppKit colour object.
    pub const fn rgba8(self) -> (u8, u8, u8, u8) {
        match self {
            Self::White => (0xFF, 0xFF, 0xFF, 0xFF),
            Self::Label => (0x00, 0x00, 0x00, 0xFF),
            Self::Accent => (0x00, 0x7A, 0xFF, 0xFF),
            Self::Rgba(red, green, blue, alpha) => (red, green, blue, alpha),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationWindowLevel {
    Normal,
    Floating,
    BelowNormal(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentationCollectionBehavior {
    pub transient: bool,
    pub ignores_cycle: bool,
    pub can_join_all_spaces: bool,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropState {
    Focus,
    DragSource,
    DragTarget,
    DragTargetActive,
    SplitResize,
    Maximized,
}

impl BackdropState {
    pub const ALL: [Self; 6] = [
        Self::Focus,
        Self::DragSource,
        Self::DragTarget,
        Self::DragTargetActive,
        Self::SplitResize,
        Self::Maximized,
    ];

    /// Direct-manipulation states produced by a pointer gesture.
    pub const fn is_drag(self) -> bool {
        matches!(
            self,
            Self::DragSource | Self::DragTarget | Self::DragTargetActive
        )
    }
}

/// One user-configurable backdrop colour.
///
/// Semantic names keep the AppKit system colour and resolve alpha from the
/// style (`background` tints stay translucent, borders stay opaque); hex values
/// carry their own alpha so an explicit `#RRGGBBAA` is never reinterpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropColor {
    None,
    Semantic(PresentationColor),
    Rgba(u8, u8, u8, u8),
}

impl BackdropColor {
    pub const fn is_none(self) -> bool {
        matches!(self, Self::None)
    }

    pub const fn alpha(self, semantic_alpha: f64) -> f64 {
        match self {
            Self::None => 0.0,
            Self::Semantic(_) => semantic_alpha,
            Self::Rgba(_, _, _, alpha) => alpha as f64 / 255.0,
        }
    }
}

/// Background tints use this alpha when the configured colour is a semantic
/// name. The band sits over arbitrary wallpaper, so the border carries the
/// signal and the tint only supports it.
pub const BACKDROP_BACKGROUND_ALPHA: f64 = 0.12;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropStateStyle {
    pub material: Option<PresentationMaterial>,
    pub background: BackdropColor,
    pub background_alpha: f64,
    pub border: BackdropColor,
    pub border_alpha: f64,
    pub border_width: f64,
    pub window_level: PresentationWindowLevel,
}

impl BackdropStateStyle {
    /// A state whose configured colours are both `none` is treated as absent:
    /// the priority order falls through to the next applicable state.
    pub const fn is_visible(self) -> bool {
        !self.background.is_none() || !self.border.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropPaint {
    pub color: BackdropColor,
    pub alpha: f64,
}

/// Fully resolved style for one surface: `None` paints are not drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropStyle {
    pub material: Option<PresentationMaterial>,
    pub blending: PresentationBlending,
    pub effect_state: PresentationState,
    pub background: Option<BackdropPaint>,
    pub border: Option<BackdropPaint>,
    pub border_width: f64,
    pub window_level: PresentationWindowLevel,
    pub collection_behavior: PresentationCollectionBehavior,
}

/// The only paint the Floating overlay owns for a state: its outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropOverlayPaint {
    pub border: BackdropPaint,
    pub border_width: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropPresentationSpec {
    pub focus: BackdropStateStyle,
    pub drag_source: BackdropStateStyle,
    pub drag_target: BackdropStateStyle,
    pub drag_target_active: BackdropStateStyle,
    pub split_resize: BackdropStateStyle,
    pub maximized: BackdropStateStyle,
    pub blending: PresentationBlending,
    pub effect_state: PresentationState,
    pub collection_behavior: PresentationCollectionBehavior,
}

impl Default for BackdropPresentationSpec {
    fn default() -> Self {
        let band = PresentationWindowLevel::BelowNormal(1);
        let state = |material, background, border, border_width, border_alpha, window_level| {
            BackdropStateStyle {
                material,
                background,
                background_alpha: BACKDROP_BACKGROUND_ALPHA,
                border,
                border_alpha,
                border_width,
                window_level,
            }
        };
        Self {
            focus: state(
                Some(PresentationMaterial::HudWindow),
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::White),
                1.0,
                1.0,
                band,
            ),
            // Drag outlines belong to the Floating overlay; the band only
            // contributes an optional padding-band tint. Widths and alphas are
            // the values the retired per-target feedback windows used, now
            // drawn on the container rectangle.
            drag_source: state(
                None,
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::White),
                3.0,
                0.92,
                band,
            ),
            drag_target: state(
                None,
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::Accent),
                2.0,
                0.58,
                band,
            ),
            drag_target_active: state(
                None,
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::White),
                4.0,
                1.0,
                band,
            ),
            split_resize: state(
                None,
                BackdropColor::Semantic(PresentationColor::Accent),
                BackdropColor::Semantic(PresentationColor::Accent),
                1.0,
                1.0,
                band,
            ),
            // The maximized border is a resident member: it is drawn in the
            // ring the real window leaves uncovered, on the Underlay panel
            // below normal windows (ADR-0038 §6).
            maximized: state(
                None,
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::Accent),
                1.0,
                1.0,
                band,
            ),
            blending: PresentationBlending::BehindWindow,
            effect_state: PresentationState::Active,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: false,
            },
        }
    }
}

impl BackdropPresentationSpec {
    pub fn from_config(config: &crate::config::BackdropConfig) -> Self {
        let mut spec = Self::default();
        if !config.enabled {
            for state in BackdropState::ALL {
                let style = spec.style_mut(state);
                style.background = BackdropColor::None;
                style.border = BackdropColor::None;
            }
            return spec;
        }
        // Every state carries both configured colours. `band_style` strips a
        // drag state's border and `overlay_paint` exposes only the outline, so
        // the two presenters never draw the same paint.
        for (state, colors) in [
            (BackdropState::Focus, config.focus),
            (BackdropState::SplitResize, config.split_resize),
            (BackdropState::Maximized, config.maximized),
            (BackdropState::DragSource, config.drag_source),
            (BackdropState::DragTarget, config.drag_target),
            (BackdropState::DragTargetActive, config.drag_target_active),
        ] {
            let style = spec.style_mut(state);
            style.background = colors.background;
            style.border = colors.border;
        }
        spec
    }

    pub const fn style(&self, state: BackdropState) -> BackdropStateStyle {
        match state {
            BackdropState::Focus => self.focus,
            BackdropState::DragSource => self.drag_source,
            BackdropState::DragTarget => self.drag_target,
            BackdropState::DragTargetActive => self.drag_target_active,
            BackdropState::SplitResize => self.split_resize,
            BackdropState::Maximized => self.maximized,
        }
    }

    fn style_mut(&mut self, state: BackdropState) -> &mut BackdropStateStyle {
        match state {
            BackdropState::Focus => &mut self.focus,
            BackdropState::DragSource => &mut self.drag_source,
            BackdropState::DragTarget => &mut self.drag_target,
            BackdropState::DragTargetActive => &mut self.drag_target_active,
            BackdropState::SplitResize => &mut self.split_resize,
            BackdropState::Maximized => &mut self.maximized,
        }
    }

    pub fn surface_style(&self, state: BackdropState) -> BackdropStyle {
        let style = self.style(state);
        BackdropStyle {
            material: style.material,
            blending: self.blending,
            effect_state: self.effect_state,
            background: (!style.background.is_none()).then(|| BackdropPaint {
                color: style.background,
                alpha: style.background.alpha(style.background_alpha),
            }),
            border: (!style.border.is_none()).then(|| BackdropPaint {
                color: style.border,
                alpha: style.border.alpha(style.border_alpha),
            }),
            border_width: style.border_width,
            window_level: style.window_level,
            collection_behavior: self.collection_behavior,
        }
    }

    /// The part of a state the BelowNormal band presenter paints.
    ///
    /// A `Floating` state lives above real windows, so the band never draws it.
    /// Drag outlines belong to the Floating overlay: a drag band keeps only its
    /// background tint, which prevents two outlines on the same container
    /// rectangle. `None` means this layer has nothing to paint for the state.
    pub fn band_style(&self, state: BackdropState) -> Option<BackdropStyle> {
        let style = self.surface_style(state);
        if matches!(style.window_level, PresentationWindowLevel::Floating) {
            return None;
        }
        let style = if state.is_drag() {
            BackdropStyle {
                border: None,
                border_width: 0.0,
                ..style
            }
        } else {
            style
        };
        (style.material.is_some() || style.background.is_some() || style.border.is_some())
            .then_some(style)
    }

    /// The outline the Floating overlay paints for a state that belongs above
    /// real windows (the three drag states). The overlay is a pure drawing
    /// layer; it never contributes to the input shape and never paints the
    /// band's background.
    pub fn overlay_paint(&self, state: BackdropState) -> Option<BackdropOverlayPaint> {
        let style = self.surface_style(state);
        let owned =
            matches!(style.window_level, PresentationWindowLevel::Floating) || state.is_drag();
        let border = style.border?;
        owned.then_some(BackdropOverlayPaint {
            border,
            border_width: style.border_width,
        })
    }
}

/// The Slot Drag Handle's grip look (ADR-0043 §3, ticket 03): a resident
/// 2×3 grid of white dots inside an invisible hit rectangle, with one color
/// per interaction state. The hit rectangle itself is never painted — it
/// drives the hover diff, the input shape and the drag hit test; the dot
/// grid is the only visible drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragHandlePresentationSpec {
    /// Dot grid shape: (columns, rows) of the 2×3 grip.
    pub dot_count: (usize, usize),
    /// One dot's diameter in points.
    pub dot_diameter: f64,
    /// Center-to-center distance between adjacent dots, in points.
    pub dot_spacing: f64,
    /// Minimum inset between the dot grid's outer edge and the hit rect's
    /// edge. The grid is centered in the hit rect, so the actual inset is
    /// this value plus the centering slack.
    pub grip_padding: f64,
    /// The hit/hover rectangle (width, height): invisible, but it drives the
    /// visible-rect diff, the input shape and the drag hit test.
    pub hit_size: (f64, f64),
    /// Static state before the pointer hovers: a faint, inert resident grip.
    pub rest_color: PresentationColor,
    pub rest_alpha: f64,
    /// Pointer inside the visible diff (ADR-0043 §5's reveal verdict).
    pub hover_color: PresentationColor,
    pub hover_alpha: f64,
    /// Mouse down while revealed, until mouse up — system-style press
    /// feedback, effective the frame the click lands.
    pub pressed_color: PresentationColor,
    pub pressed_alpha: f64,
    /// The hit rect's corner radius. The rect is never painted; the radius
    /// rides the grip container layer for symmetry with the hit geometry.
    pub corner_radius: f64,
    pub top_inset: f64,
}

impl Default for SlotDragHandlePresentationSpec {
    fn default() -> Self {
        Self {
            dot_count: (2, 3),
            dot_diameter: 3.0,
            dot_spacing: 4.0,
            grip_padding: 4.0,
            hit_size: (20.0, 20.0),
            rest_color: PresentationColor::White,
            rest_alpha: 0.55,
            hover_color: PresentationColor::White,
            hover_alpha: 0.90,
            pressed_color: PresentationColor::Accent,
            pressed_alpha: 1.0,
            corner_radius: 4.0,
            top_inset: 6.0,
        }
    }
}

/// How long the pointer must stay inside a Slot Drag Handle's visible region
/// before the handle reveals (ADR-0043 §5). Absorbs a pass-through gesture:
/// a pointer that leaves again within this delay never reveals the handle.
pub const SLOT_DRAG_HANDLE_ENTER_DELAY: std::time::Duration = std::time::Duration::from_millis(80);

/// How long the pointer must stay outside after leaving before the revealed
/// handle hides (ADR-0043 §5). Longer than the enter delay so the hide trails
/// the reveal: a quick exit-and-return inside this window does not flicker.
pub const SLOT_DRAG_HANDLE_EXIT_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractionPresentationSpec {
    pub handle_window_level: PresentationWindowLevel,
    /// Layer order inside the overlay: the grip sits above pure-drawing outlines.
    pub handle_layer_z: f64,
    pub decoration_layer_z: f64,
    pub handle_corner_radius: f64,
    pub handle_thumb_thickness: f64,
    pub handle_thumb_max_length: f64,
    pub handle_thumb_fraction: f64,
    pub handle_thumb_alpha: f64,
    pub collection_behavior: PresentationCollectionBehavior,
    pub slot_drag_handle: SlotDragHandlePresentationSpec,
}

impl Default for InteractionPresentationSpec {
    fn default() -> Self {
        Self {
            handle_window_level: PresentationWindowLevel::Floating,
            handle_layer_z: 1.0,
            decoration_layer_z: 0.0,
            handle_corner_radius: 2.0,
            handle_thumb_thickness: 8.0,
            handle_thumb_max_length: 64.0,
            handle_thumb_fraction: 0.5,
            handle_thumb_alpha: 0.6,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                // space-handles/spec.md: Split Handle windows must not enter
                // the application window cycle (Cmd+`); they are not business
                // windows and must never become a focus choice.
                ignores_cycle: true,
                can_join_all_spaces: false,
            },
            slot_drag_handle: SlotDragHandlePresentationSpec::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BackdropColor, BackdropPresentationSpec, BackdropState, InteractionPresentationSpec,
        PresentationColor, PresentationWindowLevel, SlotDragHandlePresentationSpec,
        StandInPresentationSpec,
    };

    #[test]
    fn configured_backdrop_colors_replace_only_the_configured_state() {
        let config = crate::config::BackdropConfig {
            enabled: true,
            focus: crate::config::BackdropStateConfig {
                background: BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44),
                border: BackdropColor::Semantic(PresentationColor::Accent),
            },
            ..crate::config::BackdropConfig::default()
        };
        let presentation = BackdropPresentationSpec::from_config(&config);
        let focus = presentation.style(BackdropState::Focus);
        assert_eq!(
            focus.background,
            BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44)
        );
        assert_eq!(
            focus.border,
            BackdropColor::Semantic(PresentationColor::Accent)
        );
        assert_eq!(
            presentation.style(BackdropState::DragTarget).border,
            BackdropPresentationSpec::default()
                .style(BackdropState::DragTarget)
                .border
        );

        let disabled = BackdropPresentationSpec::from_config(&crate::config::BackdropConfig {
            enabled: false,
            ..crate::config::BackdropConfig::default()
        });
        for state in BackdropState::ALL {
            assert!(!disabled.style(state).is_visible(), "{state:?}");
        }
    }

    #[test]
    fn split_handle_windows_stay_out_of_the_application_window_cycle() {
        // space-handles/spec.md and issues/01: Split Handle panels are
        // transient, single-Space and must not enter Cmd+` cycling or become a
        // focus choice.
        let interaction = InteractionPresentationSpec::default();
        assert!(interaction.collection_behavior.transient);
        assert!(interaction.collection_behavior.ignores_cycle);
        assert!(!interaction.collection_behavior.can_join_all_spaces);
    }

    #[test]
    fn backdrop_layers_split_band_and_floating_overlay_paints() {
        let backdrop = BackdropPresentationSpec::default();

        // Focus stays a BelowNormal band with its material and border.
        let focus = backdrop
            .band_style(BackdropState::Focus)
            .expect("focus is a band state");
        assert!(focus.material.is_some());
        assert!(focus.border.is_some());
        assert!(backdrop.overlay_paint(BackdropState::Focus).is_none());

        // splitResize also stays on the band.
        let split = backdrop
            .band_style(BackdropState::SplitResize)
            .expect("split resize is a band state");
        assert!(split.background.is_some());
        assert!(split.border.is_some());

        // The maximized border is a resident band: the Underlay draws it in
        // the ring the real window leaves uncovered (ADR-0038 §6).
        assert!(
            backdrop.overlay_paint(BackdropState::Maximized).is_none(),
            "the Floating overlay no longer owns maximized"
        );
        let maximized = backdrop
            .band_style(BackdropState::Maximized)
            .expect("maximized is an Underlay band");
        assert_eq!(maximized.border_width, 1.0);
        assert!(maximized.background.is_none());

        // Drag outlines belong to the overlay, never to the band.
        for (drag, width) in [
            (BackdropState::DragSource, 3.0),
            (BackdropState::DragTarget, 2.0),
            (BackdropState::DragTargetActive, 4.0),
        ] {
            assert!(backdrop.band_style(drag).is_none(), "{drag:?}");
            let overlay = backdrop
                .overlay_paint(drag)
                .unwrap_or_else(|| panic!("{drag:?} belongs to the overlay"));
            assert_eq!(overlay.border_width, width, "{drag:?}");
        }

        // A configured drag background keeps the band tint while the overlay
        // alone draws the border.
        let mut configured = backdrop;
        configured.drag_target.background = BackdropColor::Rgba(1, 2, 3, 255);
        let band = configured
            .band_style(BackdropState::DragTarget)
            .expect("the configured drag tint is a band state");
        assert!(band.background.is_some());
        assert!(band.border.is_none());
        assert_eq!(band.border_width, 0.0);
        assert!(
            configured
                .overlay_paint(BackdropState::DragTarget)
                .is_some()
        );

        // No configured colours at all: neither presenter paints the state.
        let mut unpainted = backdrop;
        for drag in [
            BackdropState::DragSource,
            BackdropState::DragTarget,
            BackdropState::DragTargetActive,
        ] {
            let style = match drag {
                BackdropState::DragSource => &mut unpainted.drag_source,
                BackdropState::DragTarget => &mut unpainted.drag_target,
                _ => &mut unpainted.drag_target_active,
            };
            style.border = BackdropColor::None;
            style.border_width = 0.0;
        }
        for drag in [
            BackdropState::DragSource,
            BackdropState::DragTarget,
            BackdropState::DragTargetActive,
        ] {
            assert!(unpainted.band_style(drag).is_none(), "{drag:?}");
            assert!(unpainted.overlay_paint(drag).is_none(), "{drag:?}");
        }
    }

    #[test]
    fn product_presentation_choices_are_explicit_engine_values() {
        let standin = StandInPresentationSpec::default();
        assert_eq!(standin.window_level, PresentationWindowLevel::Normal);
        assert!(standin.collection_behavior.transient);
        assert!(!standin.collection_behavior.can_join_all_spaces);
        assert_eq!(standin.corner_radius, 10.0);
        assert_eq!(standin.icon_side_fraction, 0.4);
        assert_eq!(standin.icon_max_side, 48.0);

        let backdrop = BackdropPresentationSpec::default();
        let focus = backdrop.style(BackdropState::Focus);
        assert_eq!(focus.window_level, PresentationWindowLevel::BelowNormal(1));
        assert_eq!(
            focus.border,
            BackdropColor::Semantic(PresentationColor::White)
        );
        assert_eq!(focus.border_width, 1.0);
        assert!(focus.material.is_some());
        assert!(backdrop.collection_behavior.transient);
        assert!(!backdrop.collection_behavior.can_join_all_spaces);
        assert_eq!(
            backdrop.style(BackdropState::Maximized).window_level,
            PresentationWindowLevel::BelowNormal(1)
        );
        for (drag, color, width, alpha) in [
            (
                BackdropState::DragSource,
                PresentationColor::White,
                3.0,
                0.92,
            ),
            (
                BackdropState::DragTarget,
                PresentationColor::Accent,
                2.0,
                0.58,
            ),
            (
                BackdropState::DragTargetActive,
                PresentationColor::White,
                4.0,
                1.0,
            ),
        ] {
            let style = backdrop.style(drag);
            assert_eq!(style.border, BackdropColor::Semantic(color), "{drag:?}");
            assert_eq!(style.border_width, width, "{drag:?}");
            assert_eq!(style.border_alpha, alpha, "{drag:?}");
            assert!(
                backdrop.band_style(drag).is_none(),
                "the Floating overlay owns drag outlines: {drag:?}"
            );
        }
        assert_eq!(
            backdrop.style(BackdropState::SplitResize).background,
            BackdropColor::Semantic(PresentationColor::Accent)
        );

        let interaction = InteractionPresentationSpec::default();
        assert_eq!(
            interaction.handle_window_level,
            PresentationWindowLevel::Floating
        );
        assert!(!interaction.collection_behavior.can_join_all_spaces);
        assert_eq!(interaction.handle_layer_z, 1.0);
        assert_eq!(interaction.decoration_layer_z, 0.0);
        assert_eq!(interaction.slot_drag_handle.top_inset, 6.0);
    }

    /// ADR-0043 §3 (ticket 03): the grip constants are the single source of
    /// truth for the hit rectangle, the dot grid and the three state colors.
    #[test]
    fn slot_drag_handle_grip_constants_match_the_adr_table() {
        let spec = SlotDragHandlePresentationSpec::default();
        assert_eq!(spec.dot_count, (2, 3));
        assert_eq!(spec.dot_diameter, 3.0);
        assert_eq!(spec.dot_spacing, 4.0);
        assert_eq!(spec.grip_padding, 4.0);
        assert_eq!(spec.hit_size, (20.0, 20.0));
        assert_eq!(spec.corner_radius, 4.0);
        assert_eq!(spec.top_inset, 6.0);
        assert_eq!(spec.rest_color, PresentationColor::White);
        assert_eq!(spec.rest_alpha, 0.55);
        assert_eq!(spec.hover_color, PresentationColor::White);
        assert_eq!(spec.hover_alpha, 0.90);
        assert_eq!(spec.pressed_color, PresentationColor::Accent);
        assert_eq!(spec.pressed_alpha, 1.0);

        // The dot grid must fit inside the hit rect with at least the
        // declared padding on every side, or the grip would paint past the
        // hover geometry it lives in.
        let (columns, rows) = spec.dot_count;
        let extent = |count| (count - 1) as f64 * spec.dot_spacing + spec.dot_diameter;
        assert!(extent(columns) + 2.0 * spec.grip_padding <= spec.hit_size.0);
        assert!(extent(rows) + 2.0 * spec.grip_padding <= spec.hit_size.1);
    }
}
