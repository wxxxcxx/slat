//! Slot Drag snapshots and target resolution.
//!
//! Slot Drag is separate from native window dragging. A gesture begins only
//! from the Spool-owned handle on the focused tiled Slot, then resolves targets
//! exclusively against the candidate slots frozen at MouseDown.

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

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragState {
    space_id: SpaceId,
    source: SlotDragTarget,
    chain: Vec<WindowId>,
    profile: SlotProfile,
    targets: Vec<SlotDragTarget>,
    windows_front_to_back: Vec<SlotDragWindowRect>,
}

impl SlotDragState {
    pub fn begin(point: Point, context: SlotDragContext<'_>) -> Option<Self> {
        let layouts = context.tree.compute_layout(context.screen_bounds);
        let source = source_slot_placement(
            context.tree,
            context.focus_owner,
            &layouts,
            context.presentation,
        )?;
        if !source.handle_rect.contains(point) {
            return None;
        }
        let leaves = context.tree.all_leaves();

        let targets = leaves
            .iter()
            .enumerate()
            .filter(|(slot, _)| *slot != source.source_slot)
            .filter_map(|(slot, (node_id, window_id))| {
                let slot_rect = *layouts.get(node_id)?;
                Some(SlotDragTarget {
                    slot,
                    window_id: *window_id,
                    slot_rect,
                    interaction_rect: context
                        .memory
                        .interaction_rect(*window_id)
                        .unwrap_or(slot_rect),
                })
            })
            .collect::<Vec<_>>();

        Some(Self {
            space_id: context.space_id,
            source: SlotDragTarget {
                slot: source.source_slot,
                window_id: source.source_window,
                slot_rect: source.slot_rect,
                interaction_rect: context
                    .memory
                    .interaction_rect(source.source_window)
                    .unwrap_or(source.slot_rect),
            },
            chain: context.tree.all_window_ids(),
            profile: context.profile.clone(),
            targets,
            windows_front_to_back: context.windows_front_to_back.to_vec(),
        })
    }

    pub fn handle_placement(
        space_id: SpaceId,
        tree: &ContainerTree,
        focus_owner: FocusOwner,
        screen_bounds: Rect,
        presentation: InteractionPresentationSpec,
    ) -> Option<SlotDragHandlePlacement> {
        let layouts = tree.compute_layout(screen_bounds);
        let source = source_slot_placement(tree, focus_owner, &layouts, presentation)?;
        Some(SlotDragHandlePlacement {
            space_id,
            source_slot: source.source_slot,
            source_window: source.source_window,
            slot_rect: source.slot_rect,
            handle_rect: source.handle_rect,
        })
    }

    pub fn source_window(&self) -> WindowId {
        self.source.window_id
    }

    pub const fn space_id(&self) -> SpaceId {
        self.space_id
    }

    pub fn target_at(&self, point: Point) -> Option<SlotDragTarget> {
        let target = self
            .targets
            .iter()
            .find(|target| target.interaction_rect.contains(point))?;
        let target_depth = self
            .windows_front_to_back
            .iter()
            .position(|window| window.window_id == target.window_id)
            .unwrap_or(self.windows_front_to_back.len());
        if self.windows_front_to_back[..target_depth]
            .iter()
            .any(|window| window.rect.contains(point))
        {
            return None;
        }
        Some(target.clone())
    }

    pub fn target_slot(&self, point: Point) -> Option<usize> {
        self.target_at(point).map(|target| target.slot)
    }

    /// Candidate targets, including the one under the pointer. The backdrop
    /// surfaces use the window identity; the slot index only matters for the
    /// swap itself.
    pub fn targets(&self) -> impl Iterator<Item = &SlotDragTarget> + '_ {
        self.targets.iter()
    }

    pub fn target_windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.targets.iter().map(|target| target.window_id)
    }

    /// The target under `point` at event-time coordinates, or `None` when the
    /// pointer is over the source, empty space, or an occluded Slot.
    pub fn window_at(&self, point: Point) -> Option<WindowId> {
        self.target_at(point).map(|target| target.window_id)
    }

    pub fn tracks_window(&self, window_id: WindowId) -> bool {
        self.chain.contains(&window_id)
    }

    pub fn is_valid(&self, space_id: SpaceId, tree: &ContainerTree, profile: &SlotProfile) -> bool {
        self.space_id == space_id && self.chain == tree.all_window_ids() && &self.profile == profile
    }
}

struct SourceSlotPlacement {
    source_slot: usize,
    source_window: WindowId,
    slot_rect: Rect,
    handle_rect: Rect,
}

fn source_slot_placement(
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
    let width = presentation
        .width
        .max(0.0)
        .min(slot_rect.size.width.max(0.0));
    let height = presentation
        .height
        .max(0.0)
        .min(slot_rect.size.height.max(0.0));
    let maximum_y = (slot_rect.origin.y + slot_rect.size.height - height).max(slot_rect.origin.y);
    Rect::new(
        slot_rect.origin.x + slot_rect.size.width - width / 2.0,
        (slot_rect.origin.y + presentation.top_inset).min(maximum_y),
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::SlotDragState;
    use crate::{
        ContainerNode, ContainerTree, FocusOwner, InteractionPresentationSpec, LayoutConfig,
        LayoutMemory, NodeId, Point, Rect, SlotProfile, SpaceId, SplitOrientation, WindowId,
    };

    fn tree() -> ContainerTree {
        let root = ContainerNode::split(
            NodeId(10),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(NodeId(1), WindowId(1)),
                ContainerNode::leaf(NodeId(2), WindowId(2)),
                ContainerNode::leaf(NodeId(3), WindowId(3)),
            ],
            Some(vec![1.0, 1.0, 1.0]),
        );
        let mut tree = ContainerTree::new(LayoutConfig {
            ..LayoutConfig::default()
        });
        tree.set_root(Some(root));
        tree
    }

    fn profile() -> SlotProfile {
        SlotProfile::from_ratios(vec![0.4, 0.6]).unwrap()
    }

    #[test]
    fn handle_placement_belongs_only_to_the_focused_tiled_slot() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let handle = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(WindowId(2)),
            bounds,
            InteractionPresentationSpec::default(),
        )
        .expect("a focused tiled window has a handle");
        assert_eq!(handle.source_slot, 1);
        assert_eq!(handle.source_window, WindowId(2));
        assert!(
            (handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0
                - (handle.slot_rect.origin.x + handle.slot_rect.size.width))
                .abs()
                < 1e-9,
            "the handle straddles the Slot's trailing edge"
        );
        assert!(
            (handle.handle_rect.origin.y
                - (handle.slot_rect.origin.y
                    + InteractionPresentationSpec::default()
                        .slot_drag_handle
                        .top_inset))
                .abs()
                < 1e-9
        );

        assert!(
            SlotDragState::handle_placement(
                SpaceId(7),
                &tree,
                FocusOwner::Floating(WindowId(2)),
                bounds,
                InteractionPresentationSpec::default(),
            )
            .is_none()
        );
    }

    /// ADR-0038 §4: the Underlay sits below real windows, so a tiled window
    /// that fills its leaf covers every pixel of the handle inside its own
    /// slot rect. Whatever the focused Slot, the handle must keep a strip of
    /// pixels outside *every* tiled window — otherwise Slot Drag has no
    /// reachable entry point at all (`RM-INPUT-002`).
    #[test]
    fn the_handle_keeps_a_clickable_pixel_outside_every_tiled_window() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let layouts = tree.compute_layout(bounds);
        let presentation = InteractionPresentationSpec::default();
        let windows = tree
            .all_leaves()
            .iter()
            .map(|(node, _)| layouts[node])
            .collect::<Vec<_>>();

        for (slot, (_, window_id)) in tree.all_leaves().iter().enumerate() {
            let placement = SlotDragState::handle_placement(
                SpaceId(7),
                &tree,
                FocusOwner::Tiling(*window_id),
                bounds,
                presentation,
            )
            .unwrap_or_else(|| panic!("Slot {slot} exposes a handle"));
            let uncovered = placement
                .uncovered_rect()
                .unwrap_or_else(|| panic!("Slot {slot}'s handle keeps pixels outside its window"));
            for window in &windows {
                assert!(
                    !rects_overlap(uncovered, *window),
                    "Slot {slot}: uncovered handle strip {uncovered:?} overlaps tiled window {window:?}"
                );
            }
            let point = placement.click_point().expect("the strip has a centre");
            assert!(placement.handle_rect.contains(point));
            assert!(
                windows.iter().all(|window| !window.contains(point)),
                "Slot {slot}: the handle click point {point:?} must be outside every tiled window"
            );
            assert!(
                SlotDragState::begin(
                    point,
                    crate::SlotDragContext {
                        space_id: SpaceId(7),
                        tree: &tree,
                        memory: &LayoutMemory::default(),
                        focus_owner: FocusOwner::Tiling(*window_id),
                        profile: &profile(),
                        screen_bounds: bounds,
                        presentation,
                        windows_front_to_back: &[],
                    },
                )
                .is_some(),
                "Slot {slot}: a click on the uncovered pixel must start Slot Drag"
            );
        }
    }

    fn rects_overlap(left: Rect, right: Rect) -> bool {
        left.origin.x < right.origin.x + right.size.width
            && right.origin.x < left.origin.x + left.size.width
            && left.origin.y < right.origin.y + right.size.height
            && right.origin.y < left.origin.y + left.size.height
    }

    #[test]
    fn only_the_handle_starts_and_the_source_slot_is_not_a_target() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let memory = LayoutMemory::default();
        let presentation = InteractionPresentationSpec::default();
        let handle = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(WindowId(2)),
            bounds,
            presentation,
        )
        .unwrap();
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );

        assert!(
            SlotDragState::begin(
                Point::new(450.0, 300.0),
                crate::SlotDragContext {
                    space_id: SpaceId(7),
                    tree: &tree,
                    memory: &memory,
                    focus_owner: FocusOwner::Tiling(WindowId(2)),
                    profile: &profile(),
                    screen_bounds: bounds,
                    presentation,
                    windows_front_to_back: &[],
                },
            )
            .is_none(),
            "a titlebar/content press outside the handle must not start Slot Drag"
        );

        let state = SlotDragState::begin(
            handle_center,
            crate::SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &[],
            },
        )
        .expect("the focused Slot handle starts Slot Drag");
        assert_eq!(state.target_slot(Point::new(150.0, 300.0)), Some(0));
        assert_eq!(state.target_slot(Point::new(750.0, 300.0)), Some(2));
        assert_eq!(state.target_slot(Point::new(450.0, 300.0)), None);
        assert_eq!(state.target_slot(Point::new(450.0, 700.0)), None);

        assert_eq!(state.source_window(), WindowId(2));
        let mut targets = state.target_windows().collect::<Vec<_>>();
        targets.sort();
        assert_eq!(targets, vec![WindowId(1), WindowId(3)]);

        assert_eq!(state.window_at(Point::new(150.0, 300.0)), Some(WindowId(1)));
        assert_eq!(state.window_at(Point::new(750.0, 300.0)), Some(WindowId(3)));
        assert!(
            state.window_at(Point::new(450.0, 300.0)).is_none(),
            "the source Slot and empty space never gain a drop-active state"
        );
    }

    #[test]
    fn frontmost_non_tiled_window_masks_the_target_but_background_occluders_do_not() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let memory = LayoutMemory::default();
        let presentation = InteractionPresentationSpec::default();
        let handle = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(WindowId(2)),
            bounds,
            presentation,
        )
        .unwrap();
        let point = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        let target_rect = Rect::new(600.0, 0.0, 300.0, 600.0);
        let front = [
            crate::SlotDragWindowRect {
                window_id: WindowId(9),
                rect: target_rect,
            },
            crate::SlotDragWindowRect {
                window_id: WindowId(3),
                rect: target_rect,
            },
        ];
        let state = SlotDragState::begin(
            point,
            crate::SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &front,
            },
        )
        .unwrap();
        assert_eq!(state.target_slot(Point::new(150.0, 300.0)), Some(0));
        assert_eq!(state.target_slot(Point::new(750.0, 300.0)), None);

        let behind = [
            crate::SlotDragWindowRect {
                window_id: WindowId(3),
                rect: target_rect,
            },
            crate::SlotDragWindowRect {
                window_id: WindowId(9),
                rect: target_rect,
            },
        ];
        let state = SlotDragState::begin(
            point,
            crate::SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &behind,
            },
        )
        .unwrap();
        assert_eq!(
            state.target_slot(Point::new(750.0, 300.0)),
            Some(2),
            "an occluder behind the target Slot must not block it"
        );
    }

    #[test]
    fn snapshot_invalidates_on_space_chain_or_profile_change() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let memory = LayoutMemory::default();
        let presentation = InteractionPresentationSpec::default();
        let handle = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(WindowId(2)),
            bounds,
            presentation,
        )
        .unwrap();
        let point = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        let state = SlotDragState::begin(
            point,
            crate::SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &[],
            },
        )
        .unwrap();

        assert!(state.is_valid(SpaceId(7), &tree, &profile()));
        assert!(!state.is_valid(SpaceId(8), &tree, &profile()));
        assert!(!state.is_valid(
            SpaceId(7),
            &tree,
            &SlotProfile::from_ratios(vec![0.3]).unwrap()
        ));

        let changed = ContainerNode::split(
            NodeId(10),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(NodeId(1), WindowId(2)),
                ContainerNode::leaf(NodeId(2), WindowId(1)),
                ContainerNode::leaf(NodeId(3), WindowId(3)),
            ],
            Some(vec![1.0, 1.0, 1.0]),
        );
        let mut changed_tree = ContainerTree::new(tree.config.clone());
        changed_tree.set_root(Some(changed));
        assert!(!state.is_valid(SpaceId(7), &changed_tree, &profile()));
    }
}
