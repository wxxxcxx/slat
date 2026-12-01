use super::primitives::{
    PresentationBlending, PresentationCollectionBehavior, PresentationColor,
    PresentationMaterial, PresentationState, PresentationWindowLevel,
};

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
