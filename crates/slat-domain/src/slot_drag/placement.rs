use crate::{
    ContainerTree, FocusOwner, InteractionPresentationSpec, LayoutMemory, LogicalWindowId, Point,
    Rect, SlotProfile, SpaceId,
};

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragTarget {
    pub slot: usize,
    pub window_id: LogicalWindowId,
    pub slot_rect: Rect,
    pub interaction_rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragWindowRect {
    pub window_id: LogicalWindowId,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragHandlePlacement {
    pub space_id: SpaceId,
    pub source_slot: usize,
    pub source_window: LogicalWindowId,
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
    ///
    /// The handle hangs above the Slot's top edge (see [`handle_rect`]), so
    /// under the current geometry this is the whole handle: none of it sits
    /// inside the source window. The clip against `slot_rect.origin.y` keeps
    /// the answer honest for a caller that hands in an overlapping handle, so
    /// "uncovered" never claims a pixel the source window owns.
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
    /// The tiled Slot the pointer hovers right now, when the daemon knows it.
    /// The handle lives on the Slot the pointer points at, not on the focused
    /// one, so a gesture starts from the hovered Slot and falls back to the
    /// focus owner only when no hover target was resolved.
    pub hovered_source: Option<LogicalWindowId>,
    pub profile: &'a SlotProfile,
    pub screen_bounds: Rect,
    pub presentation: InteractionPresentationSpec,
    pub windows_front_to_back: &'a [SlotDragWindowRect],
}

pub(super) struct SourceSlotPlacement {
    pub(super) source_slot: usize,
    pub(super) source_window: LogicalWindowId,
    pub(super) slot_rect: Rect,
    pub(super) handle_rect: Rect,
}

/// Resolve the Slot a Slot Drag Handle belongs to.
///
/// `source_window` is the tiled window the handle follows: the pointer-hovered
/// Slot when the daemon resolved one, the focus owner otherwise. The two
/// differ whenever the pointer rests over a tiled window that is not the
/// focused one, which is exactly when the handle must appear over the window
/// under the pointer (ADR-0043 §5, ticket 142).
pub(super) fn source_slot_placement(
    tree: &ContainerTree,
    source_window: LogicalWindowId,
    layouts: &std::collections::HashMap<crate::NodeId, Rect>,
    screen_bounds: Rect,
    presentation: InteractionPresentationSpec,
) -> Option<SourceSlotPlacement> {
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
        handle_rect: handle_rect(
            slot_rect,
            screen_bounds.origin.y,
            presentation.slot_drag_handle,
        ),
    })
}

/// Place the Slot Drag Handle in the gap just above the source Slot's top
/// edge, horizontally centered on that Slot, without covering one pixel of
/// the Slot's own content.
///
/// The handle is a horizontal bar riding the top gap (`space_padding +
/// container_padding`, 12pt by default) instead of straddling the Slot's
/// trailing edge: a bar above the window reads as "this window", stays clear
/// of the titlebar traffic lights, and keeps the whole hit rect off the
/// content the user came to click. The carrier is the Floating Interaction
/// Overlay (ADR-0043 §1), so pixels above the window stay clickable from
/// `PointerOrigin::Local` even though the window's own edges moved no closer.
///
/// A narrow gap degrades instead of intruding: when the available room
/// between `ceiling_y` and the Slot's top edge is shorter than the hit height,
/// the bar shrinks to the room available and stops at `ceiling_y`. A Slot
/// wider than the bar centers it; a narrower one clamps the bar to the Slot's
/// width, so the handle never spills sideways over a neighbour.
///
/// `ceiling_y` is the top of the room the bar may use — the Space's own top
/// edge, passed down by the callers as `screen_bounds.origin.y`.
pub(super) fn handle_rect(
    slot_rect: Rect,
    ceiling_y: f64,
    presentation: crate::SlotDragHandlePresentationSpec,
) -> Rect {
    let (hit_width, hit_height) = presentation.hit_size;
    let slot_width = slot_rect.size.width.max(0.0);
    let width = hit_width.max(0.0).min(slot_width);
    let available_gap = (slot_rect.origin.y - ceiling_y).max(0.0);
    let height = hit_height.max(0.0).min(available_gap);
    Rect::new(
        slot_rect.origin.x + (slot_width - width) / 2.0,
        slot_rect.origin.y - height,
        width,
        height,
    )
}
