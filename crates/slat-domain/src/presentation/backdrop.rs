use super::primitives::{
    PresentationBlending, PresentationCollectionBehavior, PresentationColor, PresentationMaterial,
    PresentationState, PresentationWindowLevel,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropState {
    DragSource,
    DragTarget,
    DragTargetActive,
    SplitResize,
    Maximized,
    Focused,
}

impl BackdropState {
    pub const ALL: [Self; 6] = [
        Self::DragSource,
        Self::DragTarget,
        Self::DragTargetActive,
        Self::SplitResize,
        Self::Maximized,
        Self::Focused,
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

/// Width of the prominent maximized-state Underlay border, in points. It sits
/// in the padding ring between the maximized window and `visibleFrame`.
pub const BACKDROP_MAXIMIZED_BORDER_WIDTH: f64 = 4.0;

/// Opacity of the maximized-state border stroke.
pub const BACKDROP_MAXIMIZED_BORDER_ALPHA: f64 = 0.95;

/// Soft glow radius around the maximized border, in points. A future flow-ring
/// animation can animate these glow fields without changing the state model.
pub const BACKDROP_MAXIMIZED_GLOW_RADIUS: f64 = 12.0;

/// Opacity of the maximized border's soft glow.
pub const BACKDROP_MAXIMIZED_GLOW_OPACITY: f64 = 0.6;

/// Width of the resident focused-tiling border, in points. It is a quiet
/// hairline, deliberately thinner than the 4pt maximized border.
pub const BACKDROP_FOCUSED_BORDER_WIDTH: f64 = 2.0;

/// Opacity of the focused border stroke (`White @ 0.65`).
pub const BACKDROP_FOCUSED_BORDER_ALPHA: f64 = 0.65;

/// Opacity of the focused border's faint neutral tint (`White @ 0.06`).
pub const BACKDROP_FOCUSED_BACKGROUND_ALPHA: f64 = 0.06;

/// Tween duration when the resident focused border slides between tiling
/// windows in the same Space, in milliseconds.
pub const BACKDROP_FOCUSED_TRANSITION_DURATION_MS: u64 = 200;

/// The centred `⇄` swap capsule the active drop target paints over the window
/// underneath (`.scratch/window-drag-redesign/spec.md` §2.3): a dark
/// translucent plate with a hairline light border and a light glyph, sized to
/// read as an exchange affordance rather than a label.
pub const SWAP_BADGE: SwapBadgePaint = SwapBadgePaint {
    size: (40.0, 24.0),
    corner_radius: 12.0,
    fill: PresentationColor::Rgba(24, 26, 30, 204),
    border: PresentationColor::White.with_alpha(0.28),
    border_width: 0.5,
    glyph: "\u{21c4}",
    glyph_color: PresentationColor::White.with_alpha(0.92),
    glyph_size: 13.0,
};

/// The look of the source window's lifted stand-in while a Slot Drag follows
/// the pointer (`.scratch/window-drag-redesign/spec.md` §2.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragLiftSpec {
    /// The lifted cover's scale relative to the source Slot: `0.95`.
    pub scale: f64,
    /// The lifted cover's window alpha while it follows the pointer.
    pub alpha: f64,
    /// The flight to the landing Slot when the drag releases, in ms.
    pub landing_duration_ms: u64,
}

impl Default for SlotDragLiftSpec {
    fn default() -> Self {
        Self {
            scale: 0.95,
            alpha: 0.92,
            landing_duration_ms: 180,
        }
    }
}

/// The window level every Underlay band is drawn on.
///
/// The level belongs to the per-Space panel, not to a state: every band state
/// shares it, so nothing about a particular state can move the panel.
pub const BACKDROP_BAND_WINDOW_LEVEL: PresentationWindowLevel =
    PresentationWindowLevel::BelowNormal(1);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropStateStyle {
    pub material: Option<PresentationMaterial>,
    pub background: BackdropColor,
    pub background_alpha: f64,
    pub border: BackdropColor,
    pub border_alpha: f64,
    pub border_width: f64,
    /// Soft glow radius drawn around a border, in points. `0.0` disables the
    /// glow; the maximized border uses it for its prominent halo.
    pub glow_radius: f64,
    /// Opacity of the soft glow. Kept separate from [`Self::glow_radius`] so a
    /// future flow-ring animation can pulse one without redefining geometry.
    pub glow_opacity: f64,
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
    pub glow_radius: f64,
    pub glow_opacity: f64,
    pub window_level: PresentationWindowLevel,
    pub collection_behavior: PresentationCollectionBehavior,
}

impl BackdropStyle {
    /// The soft glow the platform paints around this style's border, if any.
    /// The domain owns the on/off decision and sanitisation; the platform only
    /// maps the returned `(radius, opacity)` onto the layer shadow.
    pub fn glow(self) -> Option<(f64, f64)> {
        let radius = self.glow_radius.max(0.0);
        let opacity = self.glow_opacity.max(0.0);
        (self.border.is_some() && radius > 0.0 && opacity > 0.0).then_some((radius, opacity))
    }
}

/// The only paint the Floating overlay owns for a state: its veil (an
/// optional rounded dark fill), its outline, and — for the drop target — the
/// centred swap badge the drag paints over the window underneath
/// (`.scratch/window-drag-redesign/spec.md` §2.3, scheme A).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropOverlayPaint {
    pub background: Option<BackdropPaint>,
    pub border: BackdropPaint,
    pub border_width: f64,
    /// When set, a centred capsule carrying the swap glyph `⇄` is painted on
    /// top of the veil and outline.
    pub swap_badge: Option<SwapBadgePaint>,
}

/// The centred `⇄` swap capsule the active drop target paints (spec §2.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwapBadgePaint {
    /// Capsule size (width, height) in points.
    pub size: (f64, f64),
    pub corner_radius: f64,
    pub fill: PresentationColor,
    pub border: PresentationColor,
    pub border_width: f64,
    /// The exchange glyph the capsule carries.
    pub glyph: &'static str,
    pub glyph_color: PresentationColor,
    /// The glyph `⇄` drawn at this point size, centred in the capsule.
    pub glyph_size: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropPresentationSpec {
    pub drag_source: BackdropStateStyle,
    pub drag_target: BackdropStateStyle,
    pub drag_target_active: BackdropStateStyle,
    pub split_resize: BackdropStateStyle,
    pub maximized: BackdropStateStyle,
    pub focused: BackdropStateStyle,
    pub blending: PresentationBlending,
    pub effect_state: PresentationState,
    pub collection_behavior: PresentationCollectionBehavior,
}

impl Default for BackdropPresentationSpec {
    fn default() -> Self {
        let band = BACKDROP_BAND_WINDOW_LEVEL;
        let state = |material, background, border, border_width, border_alpha, window_level| {
            BackdropStateStyle {
                material,
                background,
                background_alpha: BACKDROP_BACKGROUND_ALPHA,
                border,
                border_alpha,
                border_width,
                glow_radius: 0.0,
                glow_opacity: 0.0,
                window_level,
            }
        };
        Self {
            // Drag feedback belongs to the Floating overlay; the band never
            // draws a drag state (`.scratch/window-drag-redesign/spec.md`
            // §2.3, scheme A). The source Slot is a pale rounded empty-slot
            // placeholder, the hovered target a soft dark veil with an accent
            // hairline, and every other candidate paints nothing.
            drag_source: state(
                None,
                BackdropColor::Semantic(PresentationColor::White),
                BackdropColor::Semantic(PresentationColor::White),
                1.0,
                0.20,
                band,
            ),
            drag_target: state(
                None,
                BackdropColor::None,
                BackdropColor::None,
                0.0,
                0.0,
                band,
            ),
            drag_target_active: state(
                None,
                BackdropColor::Rgba(18, 20, 24, 72),
                BackdropColor::Semantic(PresentationColor::Accent),
                2.0,
                0.85,
                band,
            ),
            // `SplitResize` paints nothing by default: a Split Handle press
            // highlights the divider itself on the Overlay (Overlay ticket 01,
            // `.scratch/split-handle-polish/`), and the accent band it used to
            // draw around the split's parent rect read as a blue border on
            // every window of the Space. The state stays configurable so a
            // user can opt back in.
            split_resize: state(
                None,
                BackdropColor::None,
                BackdropColor::None,
                1.0,
                1.0,
                band,
            ),
            // The maximized border is a resident member: it is drawn in the
            // ring the real window leaves uncovered, on the Underlay panel
            // below normal windows (ADR-0038 §6). It carries a thick accent
            // stroke plus a soft glow so the mode reads at a glance; the glow
            // fields are the extension point for a future flow-ring animation.
            maximized: BackdropStateStyle {
                glow_radius: BACKDROP_MAXIMIZED_GLOW_RADIUS,
                glow_opacity: BACKDROP_MAXIMIZED_GLOW_OPACITY,
                ..state(
                    None,
                    BackdropColor::None,
                    BackdropColor::Semantic(PresentationColor::Accent),
                    BACKDROP_MAXIMIZED_BORDER_WIDTH,
                    BACKDROP_MAXIMIZED_BORDER_ALPHA,
                    band,
                )
            },
            // The resident focus border is a quiet 2pt white hairline with a
            // faint neutral tint and no glow, so it stays clearly distinct
            // from the 4pt accent maximized border.
            focused: BackdropStateStyle {
                background_alpha: BACKDROP_FOCUSED_BACKGROUND_ALPHA,
                ..state(
                    None,
                    BackdropColor::Semantic(PresentationColor::White),
                    BackdropColor::Semantic(PresentationColor::White),
                    BACKDROP_FOCUSED_BORDER_WIDTH,
                    BACKDROP_FOCUSED_BORDER_ALPHA,
                    band,
                )
            },
            blending: PresentationBlending::BehindWindow,
            effect_state: PresentationState::Active,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: false,
                full_screen_auxiliary: false,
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
            BackdropState::DragSource => self.drag_source,
            BackdropState::DragTarget => self.drag_target,
            BackdropState::DragTargetActive => self.drag_target_active,
            BackdropState::SplitResize => self.split_resize,
            BackdropState::Maximized => self.maximized,
            BackdropState::Focused => self.focused,
        }
    }

    fn style_mut(&mut self, state: BackdropState) -> &mut BackdropStateStyle {
        match state {
            BackdropState::DragSource => &mut self.drag_source,
            BackdropState::DragTarget => &mut self.drag_target,
            BackdropState::DragTargetActive => &mut self.drag_target_active,
            BackdropState::SplitResize => &mut self.split_resize,
            BackdropState::Maximized => &mut self.maximized,
            BackdropState::Focused => &mut self.focused,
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
            glow_radius: style.glow_radius,
            glow_opacity: style.glow_opacity,
            window_level: style.window_level,
            collection_behavior: self.collection_behavior,
        }
    }

    /// The part of a state the BelowNormal band presenter paints.
    ///
    /// A `Floating` state lives above real windows, so the band never draws it.
    /// Drag feedback belongs to the Floating overlay as a whole
    /// (`window-drag-redesign` §2.3, scheme A): the source placeholder and
    /// the hovered target's veil must sit *above* the real windows, and a
    /// BelowNormal band would paint the same container rectangle underneath
    /// them. `None` means this layer has nothing to paint for the state.
    pub fn band_style(&self, state: BackdropState) -> Option<BackdropStyle> {
        let style = self.surface_style(state);
        if matches!(style.window_level, PresentationWindowLevel::Floating) || state.is_drag() {
            return None;
        }
        (style.material.is_some() || style.background.is_some() || style.border.is_some())
            .then_some(style)
    }

    /// The paint the Floating overlay owns for a state that belongs above
    /// real windows (the three drag states). The overlay is a pure drawing
    /// layer; it never contributes to the input shape. A state's veil and
    /// outline both come from its configured colours, so either one makes the
    /// state an overlay paint; the swap badge rides the active drop target
    /// only. A state with neither colour configured (the non-hovered
    /// `DragTarget` by default) resolves to nothing, so no layer is created.
    pub fn overlay_paint(&self, state: BackdropState) -> Option<BackdropOverlayPaint> {
        let style = self.surface_style(state);
        let owned =
            matches!(style.window_level, PresentationWindowLevel::Floating) || state.is_drag();
        if !owned || (style.background.is_none() && style.border.is_none()) {
            return None;
        }
        let none = BackdropPaint {
            color: BackdropColor::None,
            alpha: 0.0,
        };
        Some(BackdropOverlayPaint {
            background: style.background,
            border: style.border.unwrap_or(none),
            border_width: if style.border.is_some() {
                style.border_width
            } else {
                0.0
            },
            swap_badge: (state == BackdropState::DragTargetActive).then_some(SWAP_BADGE),
        })
    }
}
