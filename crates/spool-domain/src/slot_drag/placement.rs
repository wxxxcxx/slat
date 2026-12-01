use crate::{
    ContainerTree, FocusOwner, InteractionPresentationSpec, LayoutMemory, Point, Rect, SlotProfile,
    SpaceId, WindowId,
};

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragTarget {
    pub slot: usize,
    pub window_id: WindowId,
    pub slot_rect: Rect,
    pub interaction_rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragWindowRect {
    pub window_id: WindowId,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragHandlePlacement {
    pub space_id: SpaceId,
    pub source_slot: usize,
    pub source_window: WindowId,
    pub slot_rect: Rect,
    pub handle_rect: Rect,
    /// The handle pixels the current window stack leaves visible
    /// (ADR-0043 §2): `handle_rect` minus every occluding window above the
    /// carrier, computed by the daemon with
    /// [`crate::visible_rect_difference`] over the WindowServer's
    /// front-to-back order. Empty means no pixel is reachable — the handle
    /// is correctly hidden at this placement, whatever the reveal state
    /// machine decides. The daemon fills this before delivering the
    /// placement through the interaction port; it is the single input for
    /// the Overlay input shape and the hover judgement.
    pub visible_rects: Vec<Rect>,
    /// Whether the daemon's reveal state machine currently presents the handle
    /// (ADR-0043 §5). Hover reveal is a daemon-side decision — debounce timing
    /// is not platform state — so the delivery is purely declarative: `true`
    /// shows the layer and installs the input shape over `visible_rects`;
    /// `false` hides it and passes every click through. A hidden handle stays
    /// resident at its placement: the next reveal re-uses the same carrier.
    pub revealed: bool,
}

impl SlotDragHandlePlacement {
    /// The handle's pixels that fall outside the source Slot's own window
    /// rect. The Underlay panel sits below real windows (ADR-0038 §4), so the
    /// source window hides and swallows every pixel of the handle inside
    /// `slot_rect`; only this strip is visible and clickable. `None` means the
    /// handle has no overhang and therefore no reachable pixel at all.
    pub fn uncovered_rect(&self) -> Option<Rect> {
        let slot_right = self.slot_rect.origin.x + self.slot_rect.size.width;
        let handle_right = self.handle_rect.origin.x + self.handle_rect.size.width;
        let width = handle_right - slot_right;
        (width > 0.0 && self.handle_rect.size.height > 0.0).then(|| {
            Rect::new(
                slot_right,
                self.handle_rect.origin.y,
                width,
                self.handle_rect.size.height,
            )
        })
    }

    /// The pixel a click, a probe or a user has to hit to reach the Underlay
    /// through the tiling: the centre of [`Self::uncovered_rect`]. It is
    /// always inside `handle_rect`, so the daemon's handle hit test accepts
    /// it; what makes it reachable is that no real window covers it.
    pub fn click_point(&self) -> Option<Point> {
        self.uncovered_rect().map(|rect| {
            Point::new(
                rect.origin.x + rect.size.width / 2.0,
                rect.origin.y + rect.size.height / 2.0,
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragContext<'a> {
    pub space_id: SpaceId,
    pub tree: &'a ContainerTree,
    pub memory: &'a LayoutMemory,
    pub focus_owner: FocusOwner,
    pub profile: &'a SlotProfile,
    pub screen_bounds: Rect,
    pub presentation: InteractionPresentationSpec,
    pub windows_front_to_back: &'a [SlotDragWindowRect],
}

pub(super) struct SourceSlotPlacement {
    pub(super) source_slot: usize,
    pub(super) source_window: WindowId,
    pub(super) slot_rect: Rect,
    pub(super) handle_rect: Rect,
}

pub(super) fn source_slot_placement(
    tree: &ContainerTree,
    focus_owner: FocusOwner,
    layouts: &std::collections::HashMap<crate::NodeId, Rect>,
    presentation: InteractionPresentationSpec,
) -> Option<SourceSlotPlacement> {
    let source_window = focus_owner.tiling_window_id()?;
    let leaves = tree.all_leaves();
    let source_slot = leaves
        .iter()
        .position(|(_, window_id)| *window_id == source_window)?;
    let (source_node, _) = leaves[source_slot];
    let slot_rect = *layouts.get(&source_node)?;
    Some(SourceSlotPlacement {
        source_slot,
        source_window,
        slot_rect,
        handle_rect: handle_rect(slot_rect, presentation.slot_drag_handle),
    })
}

/// Place the Slot Drag Handle on the focused Slot's trailing edge, just below
/// its top edge, straddling the window edge the way a Split Handle straddles a
/// container seam.
///
/// The Underlay panel that carries the handle sits below real windows
/// (ADR-0038 §1-2), and a tiled window fills its whole leaf, so a handle fully
/// inside `slot_rect` has no reachable pixel: the WindowServer delivers every
/// click to the window and the daemon only arms Slot Drag from a `Local`
/// event (ADR-0038 §4). Hanging the handle on the trailing edge keeps half of
/// it in the `2 * container_padding` gap (or the Space padding when the Slot
/// is the last one), where clicks still reach the Underlay, while the half
/// over the window keeps the handle attached to the Slot it names.
///
/// The trailing edge is used rather than the leading one so the visible half
/// stays clear of the traffic lights, and the handle sits `top_inset` below
/// the top edge so it never reaches into a Split Handle thumb riding the seam
/// above the Slot.
fn handle_rect(slot_rect: Rect, presentation: crate::SlotDragHandlePresentationSpec) -> Rect {
    let (hit_width, hit_height) = presentation.hit_size;
    let width = hit_width.max(0.0).min(slot_rect.size.width.max(0.0));
    let height = hit_height.max(0.0).min(slot_rect.size.height.max(0.0));
    let maximum_y = (slot_rect.origin.y + slot_rect.size.height - height).max(slot_rect.origin.y);
    Rect::new(
        slot_rect.origin.x + slot_rect.size.width - width / 2.0,
        (slot_rect.origin.y + presentation.top_inset).min(maximum_y),
        width,
        height,
    )
}
