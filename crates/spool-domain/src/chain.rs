//! The per-Space Window Chain, Slot Profile, and their temporary Spine Tree.
//!
//! Window order and slot ratios are the tiling truth. A [`ContainerTree`] is
//! rebuilt from these facts only when geometry is needed, so tree node IDs and
//! tree edits never survive between layout passes.

use crate::{ContainerNode, ContainerTree, LayoutConfig, NodeId, SplitOrientation, WindowId};

const SPINE_SPLIT_ID_BASE: u64 = 1_u64 << 48;

pub const DEFAULT_SLOT_RATIO: f64 = 0.618_033_988_749_894_9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowChainEntry {
    pub window_id: WindowId,
    pub first_seen_seq: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowChain {
    entries: Vec<WindowChainEntry>,
}

impl WindowChain {
    pub fn from_entries(entries: Vec<WindowChainEntry>) -> Self {
        Self { entries }
    }

    pub fn entries(&self) -> &[WindowChainEntry] {
        &self.entries
    }

    pub fn window_ids(&self) -> Vec<WindowId> {
        self.entries.iter().map(|entry| entry.window_id).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn position(&self, window_id: WindowId) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.window_id == window_id)
    }

    pub fn contains(&self, window_id: WindowId) -> bool {
        self.position(window_id).is_some()
    }

    /// Adds ordered discoveries at the fallback end of the chain. Equal
    /// `first_seen_seq` values retain the desktop snapshot order supplied by
    /// the caller.
    pub fn append_discovered(&mut self, mut discovered: Vec<WindowChainEntry>) {
        discovered.sort_by_key(|entry| entry.first_seen_seq);
        for entry in discovered {
            if !self.contains(entry.window_id) {
                self.entries.push(entry);
            }
        }
    }

    /// Inserts a newly tiled window immediately after the focused window. With
    /// no tiling focus, the new window appends in the caller's discovery order.
    pub fn insert_after_focus(
        &mut self,
        entry: WindowChainEntry,
        focused: Option<WindowId>,
    ) -> usize {
        if let Some(existing) = self.position(entry.window_id) {
            self.entries.remove(existing);
        }
        let index = focused
            .and_then(|window_id| self.position(window_id))
            .map_or(self.entries.len(), |focused_index| focused_index + 1);
        self.entries.insert(index, entry);
        index
    }

    /// Inserts an entry at `slot`, clamped to the current chain bounds.
    pub fn insert_at(&mut self, entry: WindowChainEntry, slot: usize) -> usize {
        if let Some(existing) = self.position(entry.window_id) {
            self.entries.remove(existing);
        }
        let index = slot.min(self.entries.len());
        self.entries.insert(index, entry);
        index
    }

    pub fn remove(&mut self, window_id: WindowId) -> Option<usize> {
        let index = self.position(window_id)?;
        self.entries.remove(index);
        Some(index)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotProfile {
    ratios: Vec<f64>,
}

impl SlotProfile {
    pub fn is_valid_ratio(ratio: f64) -> bool {
        ratio.is_finite() && ratio > 0.0 && ratio < 1.0
    }

    pub fn from_ratios(ratios: Vec<f64>) -> Option<Self> {
        ratios
            .iter()
            .all(|ratio| Self::is_valid_ratio(*ratio))
            .then_some(Self { ratios })
    }

    pub fn ratios(&self) -> &[f64] {
        &self.ratios
    }

    pub fn into_ratios(self) -> Vec<f64> {
        self.ratios
    }

    pub fn ensure_len(&mut self, length: usize) {
        if self.ratios.len() < length {
            self.ratios.resize(length, DEFAULT_SLOT_RATIO);
        }
    }

    pub fn ratio(&self, slot: usize) -> f64 {
        self.ratios.get(slot).copied().unwrap_or(DEFAULT_SLOT_RATIO)
    }

    /// Sets one slot ratio without shortening any stored profile entries.
    pub fn set_ratio(&mut self, slot: usize, ratio: f64) -> bool {
        if !Self::is_valid_ratio(ratio) {
            return false;
        }
        self.ensure_len(slot + 1);
        if self.ratios[slot] == ratio {
            return false;
        }
        self.ratios[slot] = ratio;
        true
    }

    /// Applies a handle-drag delta to the slot's ratio. `minimum` is the
    /// container floor (`min_container_size`) expressed as a fraction of the
    /// dragged split's parent rect, so the split's ratio stops at the floor on
    /// both sides — the same clamp `ContainerTree::adjust_ratio` applied while
    /// the tree owned the ratios. A ratio already outside the floor (the
    /// profile editor is not bound by it) never gets dragged further out: such
    /// a drag is a no-op instead of a silent snap back inside. Degenerate
    /// floors (no parent extent, or a parent smaller than the floor) fall back
    /// to the user-editable ratio bounds.
    pub fn adjust_ratio(&mut self, slot: usize, delta: f64, minimum: f64) -> bool {
        if !delta.is_finite() {
            return false;
        }
        self.ensure_len(slot + 1);
        let current = self.ratios[slot];
        let (lo, hi) = if minimum > 0.0 && minimum < 0.5 {
            (minimum, 1.0 - minimum)
        } else {
            (0.001, 0.999)
        };
        let proposed = current + delta;
        let next = if (delta >= 0.0 && current >= hi) || (delta <= 0.0 && current <= lo) {
            current
        } else {
            proposed.clamp(lo, hi)
        };
        if next == current {
            return false;
        }
        self.ratios[slot] = next;
        true
    }

    /// Exposes the ratio as Container Tree child weights. The two normalized
    /// weights are `profile[k]` and `1 - profile[k]`.
    pub fn tree_weights(&self, slot: usize) -> [f64; 2] {
        let ratio = self.ratio(slot);
        [ratio / (1.0 - ratio), 1.0]
    }
}

/// Builds the disposable n-level binary Spine Tree for one layout pass.
pub fn spine_tree(
    chain: &WindowChain,
    profile: &SlotProfile,
    config: LayoutConfig,
) -> ContainerTree {
    let mut tree = ContainerTree::new(config);
    if chain.is_empty() {
        return tree;
    }

    let windows = chain.window_ids();
    let mut root =
        ContainerNode::leaf(spine_leaf_id(windows.len() - 1), windows[windows.len() - 1]);
    for slot in (0..windows.len() - 1).rev() {
        let orientation = spine_split_orientation(slot);
        root = ContainerNode::Split {
            id: spine_split_id(slot),
            orientation,
            children: vec![
                ContainerNode::leaf(spine_leaf_id(slot), windows[slot]),
                root,
            ],
            ratios: profile.tree_weights(slot).to_vec(),
        };
    }
    tree.set_root(Some(root));
    tree
}

/// The spine split for `slot` alternates orientation with depth; every reader
/// of that parity goes through here so the scheme lives in exactly one place.
pub fn spine_split_orientation(slot: usize) -> SplitOrientation {
    if slot.is_multiple_of(2) {
        SplitOrientation::Horizontal
    } else {
        SplitOrientation::Vertical
    }
}

pub fn spine_leaf_id(slot: usize) -> NodeId {
    NodeId((slot as u64) + 1)
}

pub fn spine_split_id(depth: usize) -> NodeId {
    NodeId(SPINE_SPLIT_ID_BASE + depth as u64)
}

pub fn spine_slot_for_split_id(split_id: NodeId) -> Option<usize> {
    split_id
        .0
        .checked_sub(SPINE_SPLIT_ID_BASE)
        .map(|slot| slot as usize)
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_SLOT_RATIO, SlotProfile, WindowChain, WindowChainEntry, spine_leaf_id, spine_tree,
    };
    use crate::{
        LayoutConfig, LayoutPadding, Rect, SpaceId, WindowId, WindowTileState,
        evaluate_window_state,
    };

    fn config() -> LayoutConfig {
        LayoutConfig {
            space_padding: LayoutPadding {
                top: 5.0,
                right: 5.0,
                bottom: 5.0,
                left: 5.0,
            },
            container_padding: 5.0,
            ..LayoutConfig::default()
        }
    }

    fn chain(window_ids: &[u32]) -> WindowChain {
        WindowChain::from_entries(
            window_ids
                .iter()
                .enumerate()
                .map(|(sequence, window_id)| WindowChainEntry {
                    window_id: WindowId(*window_id),
                    first_seen_seq: sequence as u64,
                })
                .collect(),
        )
    }

    fn layouts(chain: &WindowChain, profile: &SlotProfile) -> Vec<Rect> {
        let tree = spine_tree(chain, profile, config());
        let layout = tree.compute_layout(Rect::new(0.0, 0.0, 1000.0, 800.0));
        chain
            .window_ids()
            .iter()
            .enumerate()
            .map(|(slot, _)| layout[&spine_leaf_id(slot)])
            .collect()
    }

    fn assert_frames(actual: Vec<Rect>, expected: Vec<Rect>) {
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!(
                (actual.origin.x - expected.origin.x).abs() < 1e-9,
                "{actual:?} != {expected:?}"
            );
            assert!(
                (actual.origin.y - expected.origin.y).abs() < 1e-9,
                "{actual:?} != {expected:?}"
            );
            assert!(
                (actual.size.width - expected.size.width).abs() < 1e-9,
                "{actual:?} != {expected:?}"
            );
            assert!(
                (actual.size.height - expected.size.height).abs() < 1e-9,
                "{actual:?} != {expected:?}"
            );
        }
    }

    #[test]
    fn one_window_uses_the_complete_padded_screen() {
        assert_eq!(
            layouts(&chain(&[1]), &SlotProfile::default()),
            vec![Rect::new(10.0, 10.0, 980.0, 780.0)]
        );
    }

    #[test]
    fn two_windows_use_horizontal_default_ratio() {
        assert_eq!(
            layouts(&chain(&[1, 2]), &SlotProfile::default()),
            vec![
                Rect::new(10.0, 10.0, 601.853_648_862_396, 780.0),
                Rect::new(621.853_648_862_396, 10.0, 368.146_351_137_604_1, 780.0),
            ]
        );
        assert!((SlotProfile::default().ratio(0) - DEFAULT_SLOT_RATIO).abs() < f64::EPSILON);
    }

    #[test]
    fn three_windows_alternate_horizontal_then_vertical() {
        let profile = SlotProfile::from_ratios(vec![0.6, 0.7]).unwrap();
        let tree = spine_tree(&chain(&[1, 2, 3]), &profile, config());
        let root = tree.root().unwrap();
        assert_eq!(
            root.orientation(),
            Some(crate::SplitOrientation::Horizontal)
        );
        assert!((root.ratios()[0] - 1.5).abs() < 1e-12);
        assert_eq!(root.ratios()[1], 1.0);
        let second = root.children()[1].clone();
        assert_eq!(
            second.orientation(),
            Some(crate::SplitOrientation::Vertical)
        );
        assert!((second.ratios()[0] - (0.7 / 0.3)).abs() < 1e-12);
        assert_eq!(second.ratios()[1], 1.0);
        assert_frames(
            layouts(&chain(&[1, 2, 3]), &profile),
            vec![
                Rect::new(10.0, 10.0, 584.0, 780.0),
                Rect::new(604.0, 10.0, 386.0, 543.0),
                Rect::new(604.0, 563.0, 386.0, 227.0),
            ],
        );
    }

    /// `RM-INPUT-002` tiles three helper windows into the default chain. On a
    /// 1080p display (1920x1017 visible frame after the menu bar and Dock) the
    /// second Slot is about 609pt tall and the third about 372pt, while the
    /// first Slot spans the full visible height at about 993pt.
    ///
    /// The default AppKit helper's third window models an application that
    /// refuses to shrink below 550pt (the `RM-RESTORE-001` system-clamp
    /// fixture), so it degrades to a `SnapshotProxy` in the third Slot and is
    /// parked offscreen; the Slot Drag fixture lowers that minimum to 200pt so
    /// every helper stays a real window. The helper's default 900x700 maximum
    /// likewise cannot hold the first Slot, so that fixture also removes the
    /// maximum: a focused `Centered` window would sit below the Slot's top edge
    /// and the Slot Drag Handle would not be inside it.
    #[test]
    fn the_default_three_slot_chain_only_tiles_helpers_between_200_and_550_pt() {
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1017.0);
        let layout_config = LayoutConfig::default();
        let tree = spine_tree(
            &chain(&[1, 2, 3]),
            &SlotProfile::default(),
            layout_config.clone(),
        );
        let layout = tree.compute_layout(bounds);
        let first = layout[&spine_leaf_id(0)];
        let second = layout[&spine_leaf_id(1)];
        let third = layout[&spine_leaf_id(2)];
        assert!((first.size.height - 993.0).abs() < 0.5, "{first:?}");
        assert!((second.size.height - 609.1).abs() < 0.5, "{second:?}");
        assert!((third.size.height - 371.9).abs() < 0.5, "{third:?}");

        let helper = |min_height: f64| crate::WindowLimits {
            min_width: Some(320.0),
            min_height: Some(min_height),
            max_width: Some(900.0),
            max_height: Some(700.0),
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        };
        assert_eq!(
            evaluate_window_state(helper(200.0), third, bounds, &layout_config),
            WindowTileState::Normal { frame: third }
        );
        assert!(matches!(
            evaluate_window_state(helper(550.0), third, bounds, &layout_config),
            WindowTileState::SnapshotProxy { .. }
        ));
        // The first Slot alone exceeds the helper's default maximum, so the
        // fixture has to remove it rather than rely on the focused Slot.
        assert!(matches!(
            evaluate_window_state(helper(200.0), first, bounds, &layout_config),
            WindowTileState::Centered { .. }
        ));
        let relaxed = crate::WindowLimits {
            max_width: Some(10_000.0),
            max_height: Some(10_000.0),
            ..helper(200.0)
        };
        assert_eq!(
            evaluate_window_state(relaxed, first, bounds, &layout_config),
            WindowTileState::Normal { frame: first }
        );
        assert_eq!(
            evaluate_window_state(relaxed, second, bounds, &layout_config),
            WindowTileState::Normal { frame: second }
        );
        assert_eq!(
            evaluate_window_state(relaxed, third, bounds, &layout_config),
            WindowTileState::Normal { frame: third }
        );
    }

    #[test]
    fn five_windows_follow_the_slot_profile_and_depth_directions() {
        let profile = SlotProfile::from_ratios(vec![0.5, 0.6, 0.7, 0.8]).unwrap();
        let tree = spine_tree(&chain(&[1, 2, 3, 4, 5]), &profile, config());
        let root = tree.root().unwrap();
        let mut node = root;
        for (depth, orientation) in [
            crate::SplitOrientation::Horizontal,
            crate::SplitOrientation::Vertical,
            crate::SplitOrientation::Horizontal,
            crate::SplitOrientation::Vertical,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(node.orientation(), Some(orientation));
            assert!(
                (node.ratios()[0] - profile.ratio(depth) / (1.0 - profile.ratio(depth))).abs()
                    < 1e-12
            );
            node = &node.children()[1];
        }
        let frames = layouts(&chain(&[1, 2, 3, 4, 5]), &profile);
        assert_frames(
            frames,
            vec![
                Rect::new(10.0, 10.0, 485.0, 780.0),
                Rect::new(505.0, 10.0, 485.0, 464.0),
                Rect::new(505.0, 484.0, 336.5, 306.0),
                Rect::new(851.5, 484.0, 138.5, 242.8),
                Rect::new(851.5, 736.8, 138.5, 53.2),
            ],
        );
    }

    #[test]
    fn insertion_is_after_the_focused_window_and_the_new_window_becomes_focus() {
        let mut chain = chain(&[1, 2, 3]);
        let index = chain.insert_after_focus(
            WindowChainEntry {
                window_id: WindowId(9),
                first_seen_seq: 9,
            },
            Some(WindowId(2)),
        );
        assert_eq!(index, 2);
        assert_eq!(
            chain.window_ids(),
            vec![WindowId(1), WindowId(2), WindowId(9), WindowId(3)]
        );
        assert_eq!(chain.window_ids()[index], WindowId(9));
    }

    #[test]
    fn initial_discoveries_sort_by_first_seen_and_keep_snapshot_order_on_ties() {
        let mut chain = WindowChain::default();
        chain.append_discovered(vec![
            WindowChainEntry {
                window_id: WindowId(4),
                first_seen_seq: 2,
            },
            WindowChainEntry {
                window_id: WindowId(2),
                first_seen_seq: 1,
            },
            WindowChainEntry {
                window_id: WindowId(3),
                first_seen_seq: 2,
            },
        ]);
        assert_eq!(
            chain.window_ids(),
            vec![WindowId(2), WindowId(4), WindowId(3)]
        );
    }

    #[test]
    fn slot_profiles_are_not_keyed_by_window_and_do_not_shrink_on_removal() {
        let mut chain = chain(&[1, 2, 3]);
        let mut profile = SlotProfile::from_ratios(vec![0.2, 0.3, 0.4]).unwrap();
        chain.remove(WindowId(2));
        profile.ensure_len(chain.len() + 1);
        assert_eq!(chain.window_ids(), vec![WindowId(1), WindowId(3)]);
        assert_eq!(profile.ratios(), &[0.2, 0.3, 0.4]);
        assert_eq!(profile.ratio(3), DEFAULT_SLOT_RATIO);
        assert!(!format!("{profile:?}").contains("window"));
        let _ = SpaceId(1);
    }

    /// The handle drag stops at the container floor on both sides: the split's
    /// ratio never leaves `[minimum, 1 - minimum]`, so no container — and no
    /// stand-in covering it — can show a size below `min_container_size`
    /// (follow-resize ticket 03; the floor is passed by the caller as a
    /// fraction of the dragged split's parent rect).
    #[test]
    fn a_drag_delta_clamps_at_the_container_floor() {
        let mut profile = SlotProfile::from_ratios(vec![0.618]).unwrap();
        let minimum = 80.0 / 1440.0;

        assert!(profile.adjust_ratio(0, -0.9, minimum));
        assert!(
            (profile.ratio(0) - minimum).abs() < 1e-12,
            "shrinkage stops at the floor, got {}",
            profile.ratio(0)
        );

        profile = SlotProfile::from_ratios(vec![0.618]).unwrap();
        assert!(profile.adjust_ratio(0, 0.9, minimum));
        assert!(
            (profile.ratio(0) - (1.0 - minimum)).abs() < 1e-12,
            "growth stops one floor short of the sibling, got {}",
            profile.ratio(0)
        );
    }

    /// A ratio already outside the floor — set through the profile editor,
    /// which is not bound by it — never gets dragged further out, and a drag
    /// that cannot move the ratio is a no-op that does not rewrite anything.
    #[test]
    fn a_ratio_outside_the_floor_is_never_dragged_further_out() {
        let mut profile = SlotProfile::from_ratios(vec![0.999]).unwrap();
        let minimum = 80.0 / 1440.0;

        assert!(
            !profile.adjust_ratio(0, 0.05, minimum),
            "dragging further out of the legal range changes nothing"
        );
        assert_eq!(profile.ratio(0), 0.999);
        assert!(profile.adjust_ratio(0, -0.05, minimum));
        assert!(
            (profile.ratio(0) - (1.0 - minimum)).abs() < 1e-12,
            "dragging back toward the range stops at its boundary, got {}",
            profile.ratio(0)
        );
    }
}
