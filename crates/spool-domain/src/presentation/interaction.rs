use super::primitives::{
    PresentationCollectionBehavior, PresentationColor, PresentationWindowLevel,
};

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
