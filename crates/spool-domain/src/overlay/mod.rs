//! Split Divider geometry and pointer interaction.
//!
//! The control that resizes a Split is the **Split Divider** (调比分割线): a
//! full-length line on the seam between two sibling containers
//! (`.scratch/split-divider/spec.md`). Its geometry, states and hover reveal
//! live in the sibling [`split_divider`] module; this module keeps the
//! placement, hit test, cursor mapping and drag state that the daemon and the
//! platform consume.

mod split_divider;
#[cfg(test)]
mod tests;

pub use split_divider::{
    RAIL_FADE_LOCATIONS, SplitDividerHover, SplitDividerState, divider_line_thickness,
    divider_pill_length, divider_rect, divider_thickness, seam_gap,
};

use crate::{
    ContainerNode, ContainerTree, InteractionPresentationSpec, NodeId, Point, Rect,
    SlotDragHandlePlacement, SpaceId, SplitOrientation, WindowId, visible_rect_difference,
};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerCursor {
    Arrow,
    OpenHand,
    ClosedHand,
    HorizontalResize,
    VerticalResize,
}

pub trait InteractionPresenting {
    fn update_slot_drag_handle(&mut self, _placement: Option<SlotDragHandlePlacement>) {}
    /// Presents the Slot Drag Handle that belongs to `space`. `None` means the
    /// Space currently has no focused tiled Slot: the window is hidden but
    /// stays resident, and other Spaces' handles are untouched.
    fn update_slot_drag_handle_for_space(
        &mut self,
        _space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        self.update_slot_drag_handle(placement);
    }
    fn update_split_handles(&mut self, placements: &[SplitHandlePlacement]);
    fn update_split_handles_for_space(
        &mut self,
        _space: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        self.update_split_handles(placements);
    }
    /// Global pause, tiling-off or Stage Manager: clear every overlay's layers
    /// and input shape but keep the windows resident. `retain_split_handle_spaces`
    /// stays the only planned retirement path (the platform still fails closed
    /// by dropping overlays when its private input shape breaks).
    fn clear_interaction_presentation(&mut self) {}
    /// Presents one Toast on `display`'s resident Toast window: a transient
    /// line of text that holds for the spec's dwell, fades and removes itself.
    ///
    /// Declarative on purpose: the daemon decides whether a Toast is owed and
    /// produces the text; the presenter only owns "draw it once on this
    /// display's window and remove it when the fade ends". The Toast never
    /// joins an input shape — a hint must not swallow a click — and it is not
    /// a member of any Space's Interaction Overlay. A new Toast retracts every
    /// other display's in-flight Toast (global latest-wins).
    fn present_toast(
        &mut self,
        _display: &crate::DisplayId,
        _display_frame: Rect,
        _visible_frame: Rect,
        _text: &crate::ToastText,
        _spec: &crate::ToastPresentationSpec,
    ) {
    }
    /// Keeps one resident Toast window per active display: new displays get a
    /// window, changed frames are updated and vanished displays are ordered
    /// out. The daemon calls this on the refresh paths that already read the
    /// display inventory, so no extra system call is added.
    fn sync_toast_displays(&mut self, _displays: &[(crate::DisplayId, Rect)]) {}
    /// Destroys every interaction window whose Space is not in `spaces`.
    ///
    /// Space switches must pass the Known Space set, never the Visible Space
    /// set: resident handles are hidden and shown by macOS through their Space
    /// collection affinity. An empty set retires every handle, which is the
    /// daemon-stop path.
    fn retain_split_handle_spaces(&mut self, _spaces: &BTreeSet<SpaceId>) {}
    fn set_cursor(&mut self, cursor: PointerCursor);

    /// Play one focus ring on `space`'s Overlay panel: a transient glow
    /// around `window`'s live WindowServer `frame`, with `corner_radius` and
    /// the look the domain spec names.
    ///
    /// Declarative on purpose: the daemon has already decided that a ring is
    /// owed (focus edge, managed window, live geometry), and the presenter
    /// only owns "draw it once and remove it when the fade ends". The ring
    /// never joins the input shape — a glow must not swallow a click — and it
    /// never counts as a visible layer of the idle Overlay.
    fn play_focus_ring(
        &mut self,
        _space: SpaceId,
        _window: WindowId,
        _frame: Rect,
        _corner_radius: f64,
        _spec: &crate::FocusRingPresentationSpec,
    ) {
    }
}

impl PointerCursor {
    /// The resize cursor for a divider's orientation.
    ///
    /// `SplitOrientation::Horizontal` splits the parent along **width**: its
    /// children sit side by side, so its seam is a **vertical** line and the
    /// pointer must move left/right — hence `HorizontalResize`
    /// (left-right narrow). `Vertical` is the mirror image. This is the
    /// direction #113 fixed: the cursor follows the **drag**, not the axis the
    /// seam happens to be drawn on, and
    /// `the_cursor_follows_the_drag_axis_not_the_seam_axis` locks it.
    pub const fn for_handle(handle: &SplitHandlePlacement) -> Self {
        match handle.orientation {
            SplitOrientation::Horizontal => Self::HorizontalResize,
            SplitOrientation::Vertical => Self::VerticalResize,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SplitHandlePlacement {
    pub split_id: NodeId,
    pub left_child_index: usize,
    pub orientation: SplitOrientation,
    /// The full-seam hot zone: it spans the whole shared edge of the two
    /// siblings and is `max(gap, 8pt)` thick, centred on the seam. Container
    /// rects tile their parent, so the two windows' facing edges are
    /// `2 * container_padding` apart and the seam is the midpoint of that gap.
    pub handle_rect: Rect,
    pub parent_rect: Rect,
    /// The extent the drag normalises against: the parent's width for a
    /// `Horizontal` split, its height for a `Vertical` one.
    pub available_length: f64,
    /// How the painted line presents right now. Geometry production leaves it
    /// [`SplitDividerState::Idle`]; Ticket 03 makes the daemon overwrite it
    /// with the hover verdict before delivery, so the platform never
    /// re-derives the state itself.
    pub state: SplitDividerState,
    /// The raw window gap across the seam (`2 * Container Padding`), before the
    /// `min_hot_thickness` floor is applied. The painted line's width clamps
    /// this value, not the hot-zone thickness: the hot zone is floored at 8pt,
    /// so feeding it to the clamp would paint 8pt even for a zero gap.
    pub seam_gap: f64,
    /// The hot-zone pixels no window currently covers, as the daemon's
    /// occlusion difference computed them (front-to-back window order). Empty
    /// means the divider is fully hidden behind real windows: it must not
    /// reveal, must not install a shape and must let clicks fall through
    /// (`.scratch/split-divider/spec.md`). Geometry production leaves this
    /// empty; only the daemon's divider presenter fills it in, exactly like
    /// [`SplitHandlePlacement::state`].
    pub visible_rects: Vec<Rect>,
}

impl SplitHandlePlacement {
    /// The hot-zone pixels no window currently covers, computed on demand from
    /// a front-to-back occluder list. The daemon computes this once per
    /// refresh and stores it in the placement; this helper stays for the
    /// geometry tests that have no reader.
    pub fn visible_rects_against(&self, occluders_front_to_back: &[Rect]) -> Vec<Rect> {
        visible_rect_difference(self.handle_rect, occluders_front_to_back)
    }

    /// Whether `point` lands on a pixel of the hot zone that is actually
    /// visible, i.e. whether the divider should reveal and take the cursor.
    pub fn reveals_at(&self, point: Point) -> bool {
        self.visible_rects.iter().any(|rect| rect.contains(point))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitHandleDelta {
    pub split_id: NodeId,
    pub left_child_index: usize,
    pub delta: f64,
    pub parent_rect: Rect,
}

pub fn split_handle_placements(
    tree: &ContainerTree,
    screen_bounds: Rect,
) -> Vec<SplitHandlePlacement> {
    let Some(root) = tree.root() else {
        return Vec::new();
    };
    let layouts = tree.compute_container_layout(screen_bounds);
    let mut placements = Vec::new();
    let presentation = InteractionPresentationSpec::default();
    let gap = seam_gap(tree.config.container_padding);
    collect(
        root,
        &layouts,
        gap,
        divider_thickness(gap, presentation.split_divider.min_hot_thickness),
        &mut placements,
    );
    placements
}

fn collect(
    node: &ContainerNode,
    layouts: &std::collections::HashMap<NodeId, Rect>,
    gap: f64,
    thickness: f64,
    placements: &mut Vec<SplitHandlePlacement>,
) {
    let ContainerNode::Split {
        id,
        orientation,
        children,
        ..
    } = node
    else {
        return;
    };
    if children.len() > 1
        && let Some(parent_rect) = layouts.get(id).copied()
    {
        for (left_child_index, pair) in children.windows(2).enumerate() {
            let Some(left) = layouts.get(&pair[0].id()).copied() else {
                continue;
            };
            let Some(right) = layouts.get(&pair[1].id()).copied() else {
                continue;
            };
            let (handle_rect, _) = match orientation {
                SplitOrientation::Horizontal => {
                    let boundary_start = left.origin.y.max(right.origin.y);
                    let boundary_end =
                        (left.origin.y + left.size.height).min(right.origin.y + right.size.height);
                    // Container rects tile the parent, so the shared edge is the
                    // midpoint of the two windows' `2 * containerPadding` gap.
                    let center_x = (left.origin.x + left.size.width + right.origin.x) / 2.0;
                    (
                        divider_rect(
                            SplitOrientation::Horizontal,
                            boundary_start,
                            boundary_end,
                            center_x,
                            thickness,
                        ),
                        boundary_start,
                    )
                }
                SplitOrientation::Vertical => {
                    let boundary_start = left.origin.x.max(right.origin.x);
                    let boundary_end =
                        (left.origin.x + left.size.width).min(right.origin.x + right.size.width);
                    let center_y = (left.origin.y + left.size.height + right.origin.y) / 2.0;
                    (
                        divider_rect(
                            SplitOrientation::Vertical,
                            boundary_start,
                            boundary_end,
                            center_y,
                            thickness,
                        ),
                        boundary_start,
                    )
                }
            };
            placements.push(SplitHandlePlacement {
                split_id: *id,
                left_child_index,
                orientation: *orientation,
                handle_rect,
                parent_rect,
                available_length: match orientation {
                    SplitOrientation::Horizontal => parent_rect.size.width.max(0.0),
                    SplitOrientation::Vertical => parent_rect.size.height.max(0.0),
                },
                state: SplitDividerState::Idle,
                seam_gap: gap,
                visible_rects: Vec::new(),
            });
        }
    }
    for child in children {
        collect(child, layouts, gap, thickness, placements);
    }
}

pub fn split_handle_at(
    point: Point,
    placements: &[SplitHandlePlacement],
) -> Option<&SplitHandlePlacement> {
    placements
        .iter()
        .find(|placement| placement.handle_rect.contains(point))
}

#[derive(Debug, Default)]
pub struct SplitHandleDrag {
    space_id: Option<SpaceId>,
    active: Option<SplitHandlePlacement>,
    last_point: Option<Point>,
}

impl SplitHandleDrag {
    pub fn begin(
        &mut self,
        space_id: SpaceId,
        point: Point,
        placements: &[SplitHandlePlacement],
    ) -> bool {
        let Some(placement) = split_handle_at(point, placements).cloned() else {
            self.end();
            return false;
        };
        self.space_id = Some(space_id);
        self.active = Some(placement);
        self.last_point = Some(point);
        true
    }

    pub fn drag(&mut self, point: Point) -> Option<SplitHandleDelta> {
        let placement = self.active.as_ref()?;
        let previous = self.last_point.replace(point)?;
        let delta = match placement.orientation {
            SplitOrientation::Horizontal => {
                if placement.available_length <= 0.0 {
                    return None;
                }
                (point.x - previous.x) / placement.available_length
            }
            // CGEvent locations and engine coordinates both grow downward.
            SplitOrientation::Vertical => {
                if placement.available_length <= 0.0 {
                    return None;
                }
                (point.y - previous.y) / placement.available_length
            }
        };
        // A zero delta is a duplicate event or pure perpendicular motion:
        // nothing to apply. Any real delta applies, however small — the
        // cursor projects onto the boundary every tick (票 06), so a
        // magnitude floor here would silently discard slow-drag motion and
        // leave the handle behind the mouse.
        if delta == 0.0 {
            return None;
        }
        Some(SplitHandleDelta {
            split_id: placement.split_id,
            left_child_index: placement.left_child_index,
            delta,
            parent_rect: placement.parent_rect,
        })
    }

    pub fn end(&mut self) -> bool {
        self.space_id = None;
        self.last_point = None;
        self.active.take().is_some()
    }

    pub const fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The current placement of the gesture in `placements`. The frozen
    /// placement is only an identity; geometry always comes from the caller's
    /// fresh placements.
    pub fn current_placement<'a>(
        &self,
        placements: &'a [SplitHandlePlacement],
    ) -> Option<&'a SplitHandlePlacement> {
        let active = self.active.as_ref()?;
        placements.iter().find(|candidate| {
            candidate.split_id == active.split_id
                && candidate.left_child_index == active.left_child_index
                && candidate.orientation == active.orientation
        })
    }

    pub const fn space_id(&self) -> Option<SpaceId> {
        self.space_id
    }

    pub fn is_valid_for(&self, space_id: SpaceId, placements: &[SplitHandlePlacement]) -> bool {
        self.space_id == Some(space_id) && self.current_placement(placements).is_some()
    }

    pub fn cursor(&self) -> Option<PointerCursor> {
        self.active.as_ref().map(PointerCursor::for_handle)
    }
}
