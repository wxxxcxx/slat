//! Semantic presentation intents shared by the daemon and the implementation
//! package. No platform objects live here; the implementation package maps
//! these values to AppKit surfaces.

use slat_core::{DisplayId, LogicalWindowId, NodeId, Point, Rect, SpaceId, SplitOrientation};
use std::collections::BTreeSet;

/// The visual states a backdrop surface can carry.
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

/// Stable identity of a backdrop surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BackdropSurfaceKey {
    Window(LogicalWindowId),
    SplitResize,
    Focused,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropSurface {
    pub key: BackdropSurfaceKey,
    pub state: BackdropState,
    pub rect: Rect,
    pub corner_radius: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerCursor {
    Arrow,
    OpenHand,
    ClosedHand,
    HorizontalResize,
    VerticalResize,
}

impl PointerCursor {
    /// The resize cursor for a divider's orientation; the cursor follows the
    /// drag axis, not the seam axis.
    pub const fn for_handle(handle: &SplitHandlePlacement) -> Self {
        match handle.orientation {
            SplitOrientation::Horizontal => Self::HorizontalResize,
            SplitOrientation::Vertical => Self::VerticalResize,
        }
    }
}

/// The three display states of a Split Divider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitDividerState {
    #[default]
    Idle,
    Hover,
    Dragging,
}

impl SplitDividerState {
    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SplitHandlePlacement {
    pub split_id: NodeId,
    pub left_child_index: usize,
    pub orientation: SplitOrientation,
    pub handle_rect: Rect,
    pub parent_rect: Rect,
    pub available_length: f64,
    pub state: SplitDividerState,
    pub seam_gap: f64,
    pub visible_rects: Vec<Rect>,
}

impl SplitHandlePlacement {
    pub fn visible_rects_against(&self, occluders_front_to_back: &[Rect]) -> Vec<Rect> {
        visible_rect_difference(self.handle_rect, occluders_front_to_back)
    }

    pub fn reveals_at(&self, point: Point) -> bool {
        self.visible_rects.iter().any(|rect| rect.contains(point))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragHandlePlacement {
    pub space_id: SpaceId,
    pub source_slot: usize,
    pub source_window: LogicalWindowId,
    pub slot_rect: Rect,
    pub handle_rect: Rect,
    pub visible_rects: Vec<Rect>,
    pub revealed: bool,
}

impl SlotDragHandlePlacement {
    pub fn uncovered_rect(&self) -> Option<Rect> {
        let handle_bottom = self.handle_rect.origin.y + self.handle_rect.size.height;
        let height = handle_bottom.min(self.slot_rect.origin.y) - self.handle_rect.origin.y;
        (height > 0.0 && self.handle_rect.size.width > 0.0).then(|| {
            Rect::new(
                self.handle_rect.origin.x,
                self.handle_rect.origin.y,
                self.handle_rect.size.width,
                height,
            )
        })
    }

    pub fn click_point(&self) -> Option<Point> {
        self.uncovered_rect().map(|rect| {
            Point::new(
                rect.origin.x + rect.size.width / 2.0,
                rect.origin.y + rect.size.height / 2.0,
            )
        })
    }
}

/// One display's Toast window anchor and its visible frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastDisplayAnchor {
    pub display: DisplayId,
    pub display_frame: Rect,
    pub visible_frame: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastFrame {
    pub display_frame: Rect,
    pub visible_frame: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastLevel {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// Semantic Toast copy. The daemon produces the lines; the implementation
/// package renders them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastText {
    pub primary: String,
    pub secondary: Option<String>,
    pub level: ToastLevel,
    pub duration_ms: Option<u32>,
}

impl ToastText {
    pub fn new(primary: impl Into<String>) -> Self {
        Self {
            primary: primary.into(),
            secondary: None,
            level: ToastLevel::Info,
            duration_ms: None,
        }
    }

    pub fn with_secondary(primary: impl Into<String>, secondary: impl Into<String>) -> Self {
        Self {
            primary: primary.into(),
            secondary: Some(secondary.into()),
            level: ToastLevel::Info,
            duration_ms: None,
        }
    }

    pub fn info(primary: impl Into<String>) -> Self {
        Self::new(primary).with_level(ToastLevel::Info)
    }

    pub fn success(primary: impl Into<String>) -> Self {
        Self::new(primary).with_level(ToastLevel::Success)
    }

    pub fn warning(primary: impl Into<String>) -> Self {
        Self::new(primary).with_level(ToastLevel::Warning)
    }

    pub fn error(primary: impl Into<String>) -> Self {
        Self::new(primary).with_level(ToastLevel::Error)
    }

    pub fn with_detail(mut self, secondary: impl Into<String>) -> Self {
        self.secondary = Some(secondary.into());
        self
    }

    pub const fn with_level(mut self, level: ToastLevel) -> Self {
        self.level = level;
        self
    }

    pub const fn with_duration_ms(mut self, duration_ms: u32) -> Self {
        self.duration_ms = Some(duration_ms);
        self
    }

    pub fn layer_string(&self) -> String {
        match &self.secondary {
            Some(secondary) => format!("{}\n{secondary}", self.primary),
            None => self.primary.clone(),
        }
    }
}

/// One semantic colour value in the Toast style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastColor {
    None,
    White,
    Label,
    Accent,
    Rgba(u8, u8, u8, u8),
}

/// Where the notification card anchors inside a display's visible frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastPosition {
    TopLeft,
    TopCenter,
    TopRight,
    #[default]
    Center,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl ToastPosition {
    pub const fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopCenter | Self::TopRight)
    }

    pub const fn is_bottom(self) -> bool {
        matches!(
            self,
            Self::BottomLeft | Self::BottomCenter | Self::BottomRight
        )
    }
}

/// Easing curve for the Toast's fade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastEasing {
    Linear,
    #[default]
    EaseOut,
}

/// The Toast plate's shadow, resolved by the daemon from configuration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastShadowSpec {
    pub enabled: bool,
    pub opacity: f64,
    pub radius: f64,
    pub offset_y: f64,
}

impl Default for ToastShadowSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 0.48,
            radius: 22.0,
            offset_y: -8.0,
        }
    }
}

/// The Toast plate's border; a zero width paints no border.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastStrokeSpec {
    pub color: ToastColor,
    pub width: f64,
}

impl Default for ToastStrokeSpec {
    fn default() -> Self {
        Self {
            color: ToastColor::White,
            width: 0.0,
        }
    }
}

/// The complete semantic style and dwell of one edge-triggered Toast.
///
/// Every value the implementation package paints with crosses this seam; the
/// daemon resolves configuration into it and the implementation invents none
/// of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastSpec {
    pub color: ToastColor,
    pub background: ToastColor,
    pub background_alpha: f64,
    pub corner_radius: f64,
    pub padding_x: f64,
    pub padding_y: f64,
    pub shadow: ToastShadowSpec,
    pub stroke: ToastStrokeSpec,
    pub duration_ms: u32,
    pub fade_ms: u32,
    pub position: ToastPosition,
    pub top_inset: f64,
    pub edge_inset: f64,
    pub stack_gap: f64,
    pub font_size_ratio: f64,
    pub min_font_size: f64,
    pub line_height_ratio: f64,
    pub width_ratio: f64,
    pub easing: ToastEasing,
}

impl Default for ToastSpec {
    fn default() -> Self {
        Self {
            color: ToastColor::White,
            background: ToastColor::Rgba(0, 0, 0, 0xFF),
            background_alpha: 0.78,
            corner_radius: 15.0,
            padding_x: 16.0,
            padding_y: 11.0,
            shadow: ToastShadowSpec::default(),
            stroke: ToastStrokeSpec::default(),
            duration_ms: 800,
            fade_ms: 260,
            position: ToastPosition::Center,
            top_inset: 10.0,
            edge_inset: 16.0,
            stack_gap: 0.0,
            font_size_ratio: 0.04,
            min_font_size: 24.0,
            line_height_ratio: 1.4,
            width_ratio: 0.4,
            easing: ToastEasing::EaseOut,
        }
    }
}

/// Per-tick declarative presentation sync plus the two edge-triggered intents.
pub trait Presentation {
    fn sync_backdrop(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]);
    fn sync_slot_drag_handle(&mut self, space: SpaceId, placement: Option<SlotDragHandlePlacement>);
    fn sync_split_handles(&mut self, space: SpaceId, placements: &[SplitHandlePlacement]);
    fn sync_toast_displays(&mut self, displays: &[ToastDisplayAnchor]);
    fn clear_interaction(&mut self);
    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>);
    fn set_cursor(&mut self, cursor: PointerCursor);
    fn present_toast(
        &mut self,
        display: &DisplayId,
        frame: ToastFrame,
        text: &ToastText,
        spec: &ToastSpec,
    );
    fn set_standin_controls_enabled(&mut self, enabled: bool);
}

/// The sub-rectangles of `hit_rect` that no window in `occluders_front_to_back`
/// covers (ADR-0043 §2). Order in the result is unspecified.
pub fn visible_rect_difference(hit_rect: Rect, occluders_front_to_back: &[Rect]) -> Vec<Rect> {
    if !rect_is_usable(hit_rect) {
        return Vec::new();
    }
    let mut remaining = vec![hit_rect];
    for occluder in occluders_front_to_back {
        if !rect_is_usable(*occluder) {
            continue;
        }
        let mut next = Vec::new();
        for rect in &remaining {
            next.extend(subtract_rect(*rect, *occluder));
        }
        remaining = next;
        if remaining.is_empty() {
            break;
        }
    }
    remaining
}

fn rect_is_usable(rect: Rect) -> bool {
    rect.origin.x.is_finite()
        && rect.origin.y.is_finite()
        && rect.size.width.is_finite()
        && rect.size.height.is_finite()
        && rect.size.width > 0.0
        && rect.size.height > 0.0
}

fn subtract_rect(rect: Rect, cut: Rect) -> Vec<Rect> {
    let cut_right = cut.origin.x + cut.size.width;
    let cut_bottom = cut.origin.y + cut.size.height;
    let rect_right = rect.origin.x + rect.size.width;
    let rect_bottom = rect.origin.y + rect.size.height;
    if cut_right <= rect.origin.x
        || cut.origin.x >= rect_right
        || cut_bottom <= rect.origin.y
        || cut.origin.y >= rect_bottom
    {
        return vec![rect];
    }
    let inside_left = cut.origin.x.max(rect.origin.x);
    let inside_top = cut.origin.y.max(rect.origin.y);
    let inside_right = cut_right.min(rect_right);
    let inside_bottom = cut_bottom.min(rect_bottom);
    let mut pieces = Vec::with_capacity(4);
    if inside_left > rect.origin.x {
        pieces.push(Rect::new(
            rect.origin.x,
            rect.origin.y,
            inside_left - rect.origin.x,
            rect.size.height,
        ));
    }
    if rect_right > inside_right {
        pieces.push(Rect::new(
            inside_right,
            rect.origin.y,
            rect_right - inside_right,
            rect.size.height,
        ));
    }
    if inside_top > rect.origin.y {
        pieces.push(Rect::new(
            inside_left,
            rect.origin.y,
            inside_right - inside_left,
            inside_top - rect.origin.y,
        ));
    }
    if rect_bottom > inside_bottom {
        pieces.push(Rect::new(
            inside_left,
            inside_bottom,
            inside_right - inside_left,
            rect_bottom - inside_bottom,
        ));
    }
    pieces
}
