use super::{
    DEFAULT_SLOT_RATIO, SlotProfile, WindowChain, WindowChainEntry, spine_leaf_id, spine_tree,
};
use crate::legacy::layout::{evaluate_layout_effect, evaluate_placement_with_limits};
use crate::legacy::{LayoutEffect, LogicalWindowId, Rect, SpaceId};
use slat_core::{LayoutConfig, LayoutPadding, PlacementOutcome};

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

fn chain(window_ids: &[u64]) -> WindowChain {
    WindowChain::from_entries(
        window_ids
            .iter()
            .enumerate()
            .map(|(sequence, window_id)| WindowChainEntry {
                window_id: LogicalWindowId(*window_id),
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
        Some(crate::legacy::SplitOrientation::Horizontal)
    );
    assert!((root.ratios()[0] - 1.5).abs() < 1e-12);
    assert_eq!(root.ratios()[1], 1.0);
    let second = root.children()[1].clone();
    assert_eq!(
        second.orientation(),
        Some(crate::legacy::SplitOrientation::Vertical)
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

    let helper = |min_height: f64| crate::legacy::WindowLimits {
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
        evaluate_placement_with_limits(helper(200.0), None, third),
        PlacementOutcome::Normal { frame: third }
    );
    assert!(matches!(
        evaluate_layout_effect(helper(550.0), None, third, bounds, &layout_config).0,
        LayoutEffect::SnapshotProxy { .. }
    ));
    // The first Slot alone exceeds the helper's default maximum, so the
    // fixture has to remove it rather than rely on the focused Slot.
    assert!(matches!(
        evaluate_placement_with_limits(helper(200.0), None, first),
        PlacementOutcome::Centered { .. }
    ));
    let relaxed = crate::legacy::WindowLimits {
        max_width: Some(10_000.0),
        max_height: Some(10_000.0),
        ..helper(200.0)
    };
    assert_eq!(
        evaluate_placement_with_limits(relaxed, None, first),
        PlacementOutcome::Normal { frame: first }
    );
    assert_eq!(
        evaluate_placement_with_limits(relaxed, None, second),
        PlacementOutcome::Normal { frame: second }
    );
    assert_eq!(
        evaluate_placement_with_limits(relaxed, None, third),
        PlacementOutcome::Normal { frame: third }
    );
}

#[test]
fn five_windows_follow_the_slot_profile_and_depth_directions() {
    let profile = SlotProfile::from_ratios(vec![0.5, 0.6, 0.7, 0.8]).unwrap();
    let tree = spine_tree(&chain(&[1, 2, 3, 4, 5]), &profile, config());
    let root = tree.root().unwrap();
    let mut node = root;
    for (depth, orientation) in [
        crate::legacy::SplitOrientation::Horizontal,
        crate::legacy::SplitOrientation::Vertical,
        crate::legacy::SplitOrientation::Horizontal,
        crate::legacy::SplitOrientation::Vertical,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(node.orientation(), Some(orientation));
        assert!(
            (node.ratios()[0] - profile.ratio(depth) / (1.0 - profile.ratio(depth))).abs() < 1e-12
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
            window_id: LogicalWindowId(9),
            first_seen_seq: 9,
        },
        Some(LogicalWindowId(2)),
    );
    assert_eq!(index, 2);
    assert_eq!(
        chain.window_ids(),
        vec![
            LogicalWindowId(1),
            LogicalWindowId(2),
            LogicalWindowId(9),
            LogicalWindowId(3)
        ]
    );
    assert_eq!(chain.window_ids()[index], LogicalWindowId(9));
}

#[test]
fn initial_discoveries_sort_by_first_seen_and_keep_snapshot_order_on_ties() {
    let mut chain = WindowChain::default();
    chain.append_discovered(vec![
        WindowChainEntry {
            window_id: LogicalWindowId(4),
            first_seen_seq: 2,
        },
        WindowChainEntry {
            window_id: LogicalWindowId(2),
            first_seen_seq: 1,
        },
        WindowChainEntry {
            window_id: LogicalWindowId(3),
            first_seen_seq: 2,
        },
    ]);
    assert_eq!(
        chain.window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(4), LogicalWindowId(3)]
    );
}

#[test]
fn slot_profiles_are_not_keyed_by_window_and_do_not_shrink_on_removal() {
    let mut chain = chain(&[1, 2, 3]);
    let mut profile = SlotProfile::from_ratios(vec![0.2, 0.3, 0.4]).unwrap();
    chain.remove(LogicalWindowId(2));
    profile.ensure_len(chain.len() + 1);
    assert_eq!(
        chain.window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(3)]
    );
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
