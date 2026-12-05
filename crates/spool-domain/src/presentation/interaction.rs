use super::primitives::{
    PresentationCollectionBehavior, PresentationColor, PresentationWindowLevel,
};

/// The Slot Drag Handle's grip look (ADR-0043 §3, `.scratch/slot-drag-handle-top-center/`):
/// a resident 3×2 grid of white dots inside an invisible hit rectangle, with
/// one color per interaction state. The hit rectangle itself is never painted
/// — it drives the hover diff, the input shape and the drag hit test; the dot
/// grid is the only visible drawing. The bar is wide and flat because it rides
/// the horizontal gap above a Slot's top edge: 36pt wide reads as "this
/// window's handle", 10pt tall fits inside the default 12pt top gap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragHandlePresentationSpec {
    /// Dot grid shape: (columns, rows) of the 3×2 grip.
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
    /// Retained for source compatibility only: the handle used to hang
    /// `top_inset` below its Slot's top edge, and now hangs above it, so the
    /// placement ignores this field (see
    /// `crate::slot_drag::placement::handle_rect`).
    pub top_inset: f64,
}

impl Default for SlotDragHandlePresentationSpec {
    fn default() -> Self {
        Self {
            dot_count: (3, 2),
            dot_diameter: 3.0,
            dot_spacing: 4.0,
            grip_padding: 3.0,
            hit_size: (36.0, 10.0),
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
/// before the handle reveals (`.scratch/slot-drag-handle-top-center/spec.md`).
/// Zero: the pointer landing on the handle's reachable pixel shows it on that
/// same event, so the control feels immediate. A pass-through crossing no
/// longer needs absorbing — the handle only reveals once the pointer is on it,
/// and its hide is what gets debounced.
pub const SLOT_DRAG_HANDLE_ENTER_DELAY: std::time::Duration = std::time::Duration::from_millis(0);

/// How long the pointer must stay outside after leaving before the revealed
/// handle hides (ADR-0043 §5). Longer than the enter delay so the hide trails
/// the reveal: a quick exit-and-return inside this window does not flicker.
pub const SLOT_DRAG_HANDLE_EXIT_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

/// How long the pointer must stay outside before the revealed Split Divider
/// hides (`.scratch/split-divider/spec.md`). There is deliberately no enter
/// delay counterpart: a pointer inside an un-occluded hot-zone pixel shows the
/// divider on that same event, so the control feels immediate while the hide
/// still trails it instead of flickering on an edge crossing.
pub const SPLIT_DIVIDER_ENTER_DELAY: std::time::Duration = std::time::Duration::from_millis(0);

/// See [`SPLIT_DIVIDER_ENTER_DELAY`].
pub const SPLIT_DIVIDER_EXIT_DELAY: std::time::Duration = std::time::Duration::from_millis(120);

/// The Split Divider's look and reveal proportions
/// (`.scratch/split-divider/spec.md`, `.scratch/split-divider/issues/01`).
///
/// The control is a full-length line on the seam between two sibling
/// containers, carried by the resident BelowNormal Underlay panel (ADR-0038,
/// ADR-0043 §1) rather than the Floating Interaction Overlay, so real windows
/// occlude it naturally.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitDividerPresentationSpec {
    /// The hot zone never gets thinner than this across the seam, so a
    /// zero-padding layout still has a reachable band.
    pub min_hot_thickness: f64,
    /// The painted line never gets thinner than this.
    pub min_line_thickness: f64,
    /// The painted line never gets thicker than this; a large window gap stays
    /// a thin, precise line instead of a slab.
    pub max_line_thickness: f64,
    pub color: PresentationColor,
    /// Idle: the divider is painted nothing at all.
    pub idle_alpha: f64,
    /// Hover: pointer inside an un-occluded hot-zone pixel.
    pub hover_alpha: f64,
    /// Dragging: mouse down on the revealed divider.
    pub dragging_alpha: f64,
}

impl Default for SplitDividerPresentationSpec {
    fn default() -> Self {
        Self {
            min_hot_thickness: 8.0,
            min_line_thickness: 4.0,
            max_line_thickness: 8.0,
            color: PresentationColor::White,
            idle_alpha: 0.0,
            hover_alpha: 0.6,
            dragging_alpha: 0.9,
        }
    }
}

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
    /// The Split Divider's look and reveal proportions. Replaces the historical
    /// 64pt thumb, which `handle_thumb_*` still sizes for the platform's
    /// unchanged pill geometry (Ticket 02 owns the visual switch).
    pub split_divider: SplitDividerPresentationSpec,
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
            split_divider: SplitDividerPresentationSpec::default(),
        }
    }
}
