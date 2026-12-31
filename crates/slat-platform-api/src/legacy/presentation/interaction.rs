use super::primitives::{
    PresentationCollectionBehavior, PresentationColor, PresentationWindowLevel,
};

/// The Slot Drag Handle's grip look (ADR-0043 §3 as redesigned by
/// `.scratch/window-drag-redesign/spec.md` §2.1): a floating pill centred on
/// the top edge of a Slot — a dark translucent plate with a hairline light
/// border — holding a 2×3 grid of fine dots. The hit rectangle is the pill
/// itself, so what the user sees is exactly what takes the hover, the input
/// shape and the drag hit test. One colour per interaction state lives on the
/// dots; the plate stays put across states.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragHandlePresentationSpec {
    /// Dot grid shape: (columns, rows) of the 2×3 grip — two rows of three
    /// dots, so the grid is wider than tall like the pill holding it.
    pub dot_count: (usize, usize),
    /// One dot's diameter in points.
    pub dot_diameter: f64,
    /// Center-to-center distance between adjacent dots, in points.
    pub dot_spacing: f64,
    /// Minimum inset between the dot grid's outer edge and the hit rect's
    /// edge. The grid is centered in the hit rect, so the actual inset is
    /// this value plus the centering slack.
    pub grip_padding: f64,
    /// The pill plate (width, height). It is both the visible pill and the
    /// hit rectangle, so it drives the visible-rect diff, the input shape and
    /// the drag hit test.
    pub hit_size: (f64, f64),
    /// The pill plate's fill: a dark translucent material that reads over any
    /// window content (`rgba(24, 26, 30, 0.72)`).
    pub plate_fill: PresentationColor,
    /// The plate's hairline light border colour, border included
    /// (`rgba(255, 255, 255, 0.25)`).
    pub plate_border: PresentationColor,
    /// The plate's border width in points.
    pub plate_border_width: f64,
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
    /// The pill's corner radius: half the height makes a full capsule.
    pub corner_radius: f64,
}

impl Default for SlotDragHandlePresentationSpec {
    fn default() -> Self {
        Self {
            dot_count: (3, 2),
            dot_diameter: 2.0,
            dot_spacing: 3.0,
            grip_padding: 3.0,
            hit_size: (48.0, 14.0),
            plate_fill: PresentationColor::Rgba(24, 26, 30, 184),
            plate_border: PresentationColor::White.with_alpha(0.25),
            plate_border_width: 0.5,
            rest_color: PresentationColor::White,
            rest_alpha: 0.55,
            hover_color: PresentationColor::White,
            hover_alpha: 0.90,
            pressed_color: PresentationColor::Accent,
            pressed_alpha: 1.0,
            corner_radius: 7.0,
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
