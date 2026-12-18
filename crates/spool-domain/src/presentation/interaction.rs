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
/// hides (`.scratch/split-divider/spec.md`). The enter is immediate — a
/// pointer inside an un-occluded hot-zone pixel shows the divider on that same
/// event — so the control feels immediate while the hide still trails it
/// instead of flickering on an edge crossing.
pub const SPLIT_DIVIDER_EXIT_DELAY: std::time::Duration = std::time::Duration::from_millis(120);

/// The Split Divider's look and reveal proportions
/// (`.scratch/split-divider/spec.md`, `.scratch/split-handle-polish/spec.md`).
///
/// The control is a full-length rail line on the seam between two sibling
/// containers with a centred grip pill, carried by the Floating Interaction
/// Overlay (ADR-0045) so a neighbouring window's resize edge cannot take the
/// click. Every colour, width and length of the rail and the pill comes from
/// here; the platform only maps them onto layers. The hot zone is geometry,
/// not paint, and is the one field the redesign left untouched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitDividerPresentationSpec {
    /// The hot zone never gets thinner than this across the seam, so a
    /// zero-padding layout still has a reachable band.
    pub min_hot_thickness: f64,
    /// The rail line's thickness while the pointer hovers it.
    pub hover_line_thickness: f64,
    /// The rail line's thickness while the user drags it.
    pub dragging_line_thickness: f64,
    /// Hover rail colour; the line fades out towards both seam ends.
    pub hover_line_color: PresentationColor,
    pub hover_line_alpha: f64,
    /// Dragging rail colour: the accent line reads as the active control.
    pub dragging_line_color: PresentationColor,
    pub dragging_line_alpha: f64,
    /// Soft glow around the dragging rail, in points. `0.0` disables it.
    pub dragging_glow_radius: f64,
    pub dragging_glow_opacity: f64,
    /// The centred grip pill's thickness across the seam; its own alpha is
    /// baked into the fill and border colours.
    pub pill_thickness: f64,
    /// The pill's length along the seam while hovering.
    pub hover_pill_length: f64,
    /// The pill's length along the seam while dragging: longer, so the
    /// stretch reads as the control taking the gesture.
    pub dragging_pill_length: f64,
    /// The pill's hairline highlight border, in points.
    pub pill_border_width: f64,
    pub hover_pill_fill: PresentationColor,
    pub hover_pill_border: PresentationColor,
    pub dragging_pill_fill: PresentationColor,
    pub dragging_pill_border: PresentationColor,
}

impl Default for SplitDividerPresentationSpec {
    fn default() -> Self {
        Self {
            min_hot_thickness: 8.0,
            hover_line_thickness: 1.0,
            dragging_line_thickness: 2.0,
            hover_line_color: PresentationColor::White,
            hover_line_alpha: 0.45,
            dragging_line_color: PresentationColor::Accent,
            dragging_line_alpha: 0.90,
            dragging_glow_radius: 4.0,
            dragging_glow_opacity: 0.45,
            pill_thickness: 4.0,
            hover_pill_length: 36.0,
            dragging_pill_length: 48.0,
            pill_border_width: 0.5,
            hover_pill_fill: PresentationColor::Rgba(24, 26, 30, 184),
            hover_pill_border: PresentationColor::White.with_alpha(0.35),
            dragging_pill_fill: PresentationColor::Accent.with_alpha(0.95),
            dragging_pill_border: PresentationColor::White.with_alpha(0.65),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractionPresentationSpec {
    pub handle_window_level: PresentationWindowLevel,
    /// Layer order inside the overlay: the grip sits above pure-drawing outlines.
    pub handle_layer_z: f64,
    pub decoration_layer_z: f64,
    pub collection_behavior: PresentationCollectionBehavior,
    pub slot_drag_handle: SlotDragHandlePresentationSpec,
    /// The Split Divider's look and reveal proportions: the rail line and
    /// the grip pill's width, length, colour and glow all come from here, so
    /// no other field describes the divider.
    pub split_divider: SplitDividerPresentationSpec,
}

impl Default for InteractionPresentationSpec {
    fn default() -> Self {
        Self {
            handle_window_level: PresentationWindowLevel::Floating,
            handle_layer_z: 1.0,
            decoration_layer_z: 0.0,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                // space-handles/spec.md: Split Handle windows must not enter
                // the application window cycle (Cmd+`); they are not business
                // windows and must never become a focus choice.
                ignores_cycle: true,
                can_join_all_spaces: false,
                full_screen_auxiliary: false,
            },
            slot_drag_handle: SlotDragHandlePresentationSpec::default(),
            split_divider: SplitDividerPresentationSpec::default(),
        }
    }
}
