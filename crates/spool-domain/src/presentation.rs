//! Product presentation values consumed by generic Apple window adapters.
//!
//! AppKit objects stay in `spool-platform`; visual choices such as material,
//! color, level, and proportions live here as explicit engine-owned specs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationMaterial {
    HudWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationBlending {
    BehindWindow,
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

/// The status a backdrop surface expresses. A window carries at most one.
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
            maximized: state(
                None,
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::Accent),
                1.0,
                1.0,
                PresentationWindowLevel::Floating,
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
    /// real windows (`maximized`, and the three drag states). The overlay is a
    /// pure drawing layer; it never contributes to the input shape and never
    /// paints the band's background.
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragHandlePresentationSpec {
    pub width: f64,
    pub height: f64,
    pub top_inset: f64,
    pub corner_radius: f64,
    pub fill_color: PresentationColor,
    pub fill_alpha: f64,
    pub window_level: PresentationWindowLevel,
    pub collection_behavior: PresentationCollectionBehavior,
}

impl Default for SlotDragHandlePresentationSpec {
    fn default() -> Self {
        Self {
            width: 24.0,
            height: 18.0,
            top_inset: 6.0,
            corner_radius: 6.0,
            fill_color: PresentationColor::Accent,
            fill_alpha: 0.68,
            window_level: PresentationWindowLevel::Floating,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                // The Slot Drag Handle is a direct-manipulation affordance, not
                // a business window: it must never enter Cmd+` cycling.
                ignores_cycle: true,
                can_join_all_spaces: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractionPresentationSpec {
    pub handle_window_level: PresentationWindowLevel,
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
        PresentationColor, PresentationWindowLevel, StandInPresentationSpec,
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
        assert!(interaction.slot_drag_handle.collection_behavior.transient);
        assert!(
            interaction
                .slot_drag_handle
                .collection_behavior
                .ignores_cycle
        );
        assert!(
            !interaction
                .slot_drag_handle
                .collection_behavior
                .can_join_all_spaces
        );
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

        // The maximized state lives above the covering window.
        assert!(backdrop.band_style(BackdropState::Maximized).is_none());
        let maximized = backdrop
            .overlay_paint(BackdropState::Maximized)
            .expect("maximized belongs to the Floating overlay");
        assert_eq!(maximized.border_width, 1.0);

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
            PresentationWindowLevel::Floating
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
        assert_eq!(interaction.slot_drag_handle.width, 24.0);
        assert_eq!(interaction.slot_drag_handle.height, 18.0);
        assert_eq!(interaction.slot_drag_handle.top_inset, 6.0);
        assert_eq!(
            interaction.slot_drag_handle.fill_color,
            PresentationColor::Accent
        );
    }
}
