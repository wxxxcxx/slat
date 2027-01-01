//! The Split Divider member tests, split out of [`super::split`] so the
//! production file stays inside the file-policy limit.
//!
//! They measure the layer tree itself (`root.sublayers`), not the Rust
//! containers, because the ghost-layer bug lives exactly in the difference
//! between the two.

use super::{SplitMembers, revealed_hot_zones};
use objc2::rc::Retained;
use objc2_core_foundation::CGPoint;
use objc2_quartz_core::{CAGradientLayer, CALayer};
use slat_core::SplitOrientation;
use slat_platform_api::legacy::{
    InteractionPresentationSpec, NodeId, Rect, SpaceId, SplitDividerState, SplitHandlePlacement,
};

fn placement(state: SplitDividerState, reachable: &[Rect]) -> SplitHandlePlacement {
    SplitHandlePlacement {
        split_id: NodeId(3),
        left_child_index: 0,
        orientation: SplitOrientation::Horizontal,
        handle_rect: Rect::new(494.0, 25.0, 12.0, 750.0),
        parent_rect: Rect::new(0.0, 25.0, 1000.0, 750.0),
        available_length: 1000.0,
        state,
        seam_gap: 12.0,
        visible_rects: reachable.to_vec(),
    }
}

/// The panel must stay click-through at rest: an `Idle` divider owns no
/// pixel even though its reachable set was already computed.
#[test]
fn an_idle_divider_contributes_no_input_pixels() {
    let idle = placement(
        SplitDividerState::Idle,
        &[Rect::new(494.0, 25.0, 12.0, 750.0)],
    );
    assert!(revealed_hot_zones(std::iter::once(&idle)).is_empty());
}

#[test]
fn a_revealed_divider_contributes_exactly_its_reachable_pixels() {
    let reachable = [
        Rect::new(494.0, 25.0, 12.0, 300.0),
        Rect::new(494.0, 500.0, 12.0, 275.0),
    ];
    for state in [SplitDividerState::Hover, SplitDividerState::Dragging] {
        let divider = placement(state, &reachable);
        assert_eq!(
            revealed_hot_zones(std::iter::once(&divider)),
            reachable.to_vec(),
            "{state:?}"
        );
    }
}

/// A revealed divider whose every pixel is covered must add nothing: the
/// covering window keeps its clicks.
#[test]
fn a_revealed_but_fully_covered_divider_adds_no_pixel() {
    let covered = placement(SplitDividerState::Hover, &[]);
    assert!(revealed_hot_zones(std::iter::once(&covered)).is_empty());
}

#[test]
fn two_divider_kinds_of_members_union_their_pixels() {
    let first = placement(SplitDividerState::Hover, &[Rect::new(1.0, 2.0, 3.0, 4.0)]);
    let second = placement(
        SplitDividerState::Dragging,
        &[Rect::new(5.0, 6.0, 7.0, 8.0)],
    );
    assert_eq!(
        revealed_hot_zones([&first, &second].into_iter()),
        vec![Rect::new(1.0, 2.0, 3.0, 4.0), Rect::new(5.0, 6.0, 7.0, 8.0)]
    );
}

/// Stands in for the overlay content view's layer: the real owner of every
/// divider layer once it has been added.
fn root_layer() -> Retained<CALayer> {
    CALayer::new()
}

/// The layers a viewer would actually see, taken from `root.sublayers`
/// rather than from the Rust containers that `facts()` counts. The ghost
/// bug lives exactly in the difference between the two.
fn sublayers(root: &CALayer) -> Vec<Retained<CALayer>> {
    // SAFETY: the root is a test-created layer on this thread; nothing else
    // mutates its sublayers.
    unsafe { root.sublayers() }
        .map(|sublayers| sublayers.to_vec())
        .unwrap_or_default()
}

fn drawn_layers(root: &CALayer) -> usize {
    sublayers(root).len()
}

/// The gradient layers on the root: a revealed divider's rail strips.
fn rails(root: &CALayer) -> Vec<Retained<CAGradientLayer>> {
    sublayers(root)
        .into_iter()
        .filter_map(|layer| layer.downcast::<CAGradientLayer>().ok())
        .collect()
}

/// The one non-gradient layer on the root: a revealed divider's pill.
fn pill(root: &CALayer) -> Retained<CALayer> {
    sublayers(root)
        .into_iter()
        .find(|layer| layer.clone().downcast::<CAGradientLayer>().is_err())
        .expect("one pill layer")
}

/// Whether two layer handles are the same layer object.
fn same_layer(first: &CALayer, second: &CALayer) -> bool {
    std::ptr::eq(first as *const CALayer, second as *const CALayer)
}

/// Whether the root carries no pill layer at all.
fn no_pill(root: &CALayer) -> bool {
    sublayers(root)
        .iter()
        .all(|layer| layer.clone().downcast::<CAGradientLayer>().is_ok())
}

fn present(
    members: &mut SplitMembers,
    root: &Retained<CALayer>,
    state: SplitDividerState,
    reachable: &[Rect],
) {
    members.present(
        root,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        SpaceId(1),
        &[placement(state, reachable)],
        InteractionPresentationSpec::default(),
    );
}

/// ADR-0045 §4 measured on the layer tree, not on the `Vec`: an `Idle`
/// divider stands its layers down, so a second reveal shows one line
/// instead of adding a second one next to the ghost of the first.
#[test]
fn an_idle_divider_retires_its_layers_from_the_layer_tree() {
    let root = root_layer();
    let mut members = SplitMembers::default();
    let reachable = [Rect::new(494.0, 25.0, 12.0, 750.0)];

    present(&mut members, &root, SplitDividerState::Hover, &reachable);
    assert_eq!(
        drawn_layers(&root),
        2,
        "hover paints one rail strip and a pill"
    );

    present(&mut members, &root, SplitDividerState::Idle, &reachable);
    assert_eq!(
        drawn_layers(&root),
        0,
        "idle must not leave a hover-coloured strip or pill behind"
    );

    present(&mut members, &root, SplitDividerState::Hover, &reachable);
    present(&mut members, &root, SplitDividerState::Dragging, &reachable);
    present(&mut members, &root, SplitDividerState::Idle, &reachable);
    assert_eq!(
        drawn_layers(&root),
        0,
        "a second hover session leaves no line at all, not two"
    );
}

/// A window sliding over the seam's centre splits one run into two: the
/// strip count stays two (two runs either way) and the pill leaves the tree
/// with the centre it sat on. Merging back to one run retires the dropped
/// strip and brings the pill back.
#[test]
fn a_covered_seam_centre_retires_the_pill_and_a_dropped_run_its_strip() {
    let root = root_layer();
    let mut members = SplitMembers::default();
    let whole = [Rect::new(494.0, 25.0, 12.0, 750.0)];
    let two_runs = [
        Rect::new(494.0, 25.0, 12.0, 300.0),
        Rect::new(494.0, 500.0, 12.0, 275.0),
    ];

    present(&mut members, &root, SplitDividerState::Hover, &whole);
    assert_eq!(drawn_layers(&root), 2, "one rail strip and the pill");

    present(&mut members, &root, SplitDividerState::Hover, &two_runs);
    assert_eq!(rails(&root).len(), 2, "two runs paint two strips");
    assert!(
        no_pill(&root),
        "a window over the seam centre takes the pill out of the tree"
    );

    present(&mut members, &root, SplitDividerState::Hover, &whole);
    assert_eq!(rails(&root).len(), 1, "the merged run retires a strip");
    assert!(!pill(&root).isHidden(), "the pill returns with the centre");
    present(&mut members, &root, SplitDividerState::Idle, &[]);
    assert_eq!(drawn_layers(&root), 0);
}

/// Both whole-member paths — a boundary that vanished from the presentation
/// and an explicit `clear` — stand their layers down as well, pill
/// included.
#[test]
fn a_vanished_boundary_and_a_clear_retire_their_layers() {
    let root = root_layer();
    let mut members = SplitMembers::default();
    let reachable = [Rect::new(494.0, 25.0, 12.0, 750.0)];

    present(&mut members, &root, SplitDividerState::Hover, &reachable);
    assert_eq!(drawn_layers(&root), 2);
    members.present(
        &root,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        SpaceId(1),
        &[],
        InteractionPresentationSpec::default(),
    );
    assert_eq!(
        drawn_layers(&root),
        0,
        "a vanished boundary leaves no layer"
    );

    present(&mut members, &root, SplitDividerState::Hover, &reachable);
    assert_eq!(drawn_layers(&root), 2);
    members.clear();
    assert_eq!(drawn_layers(&root), 0, "clear removes every divider layer");
}

/// The `split_id`/`left_child_index` key excludes geometry, so a repeated
/// key would let one member overwrite another in the next map. The member
/// it replaces is still on the root from an earlier presentation, so it
/// must be retired before the overwrite, not dropped with the map entry.
#[test]
fn a_repeated_key_retires_the_member_it_replaces() {
    let root = root_layer();
    let mut members = SplitMembers::default();
    let spec = InteractionPresentationSpec::default();
    let one_run = placement(
        SplitDividerState::Hover,
        &[Rect::new(494.0, 25.0, 12.0, 750.0)],
    );
    let two_runs = placement(
        SplitDividerState::Dragging,
        &[
            Rect::new(494.0, 25.0, 12.0, 300.0),
            Rect::new(494.0, 500.0, 12.0, 275.0),
        ],
    );

    members.present(
        &root,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        SpaceId(1),
        std::slice::from_ref(&one_run),
        spec,
    );
    assert_eq!(drawn_layers(&root), 2);
    members.present(
        &root,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        SpaceId(1),
        &[one_run, two_runs],
        spec,
    );
    assert_eq!(
        rails(&root).len(),
        2,
        "the replaced member's strip must not stay on the root: only the \
         two runs of the second placement remain"
    );
    assert_eq!(
        drawn_layers(&root),
        2,
        "the second placement's centre is covered by the seam gap, so it \
         shows two strips and no pill"
    );
}

/// The pill is one layer on the seam centre: it survives a repaint of the
/// same geometry and re-enters the tree when a covering window leaves,
/// without a rebuild of the rail.
#[test]
fn the_pill_is_one_reused_layer_across_a_repaint() {
    let root = root_layer();
    let mut members = SplitMembers::default();
    let whole = [Rect::new(494.0, 25.0, 12.0, 750.0)];
    present(&mut members, &root, SplitDividerState::Hover, &whole);
    let first = pill(&root);
    assert!(!first.isHidden(), "a reachable centre shows the pill");
    assert_eq!(first.borderWidth(), 0.5);

    present(&mut members, &root, SplitDividerState::Hover, &whole);
    assert!(
        same_layer(&first, &pill(&root)),
        "the pill layer is reused across a repaint"
    );

    present(&mut members, &root, SplitDividerState::Dragging, &whole);
    let stretched = pill(&root);
    assert!(
        same_layer(&first, &stretched) && !stretched.isHidden(),
        "dragging keeps the pill and stretches it in place"
    );
    assert_eq!(stretched.frame().size.height, 48.0);
}

/// The rail carries the two-end fade along the seam axis and glows only
/// while dragging. A `Horizontal` split's seam is vertical, so the
/// gradient runs bottom to top; a `Vertical` split's seam is horizontal,
/// so it runs left to right. The four stops are clear/opaque/opaque/clear
/// at `0 / 0.15 / 0.85 / 1`.
#[test]
fn the_rail_fades_along_the_seam_and_glows_only_while_dragging() {
    let root = root_layer();
    let mut members = SplitMembers::default();
    let whole = [Rect::new(494.0, 25.0, 12.0, 750.0)];
    present(&mut members, &root, SplitDividerState::Hover, &whole);
    let rail = rails(&root).pop().expect("one rail strip");
    assert_eq!(
        (rail.startPoint(), rail.endPoint()),
        (CGPoint::new(0.5, 0.0), CGPoint::new(0.5, 1.0)),
        "a vertical seam fades along its height, bottom to top"
    );
    let locations: Vec<f64> = rail
        .locations()
        .expect("the fade has four stops")
        .to_vec()
        .iter()
        .map(|stop| stop.doubleValue())
        .collect();
    assert_eq!(locations, vec![0.0, 0.15, 0.85, 1.0]);
    assert_eq!(
        rail.colors().map(|colors| colors.count()),
        Some(4),
        "clear, opaque, opaque, clear"
    );
    assert_eq!(rail.shadowOpacity(), 0.0, "a hover rail does not glow");

    present(&mut members, &root, SplitDividerState::Dragging, &whole);
    let rail = rails(&root)
        .pop()
        .expect("the rail strip survives the repaint");
    assert_eq!(rail.shadowOpacity(), 0.45);
    assert_eq!(rail.shadowRadius(), 4.0);
    assert_eq!(
        rail.frame().size.width,
        2.0,
        "dragging thickens the rail on the same layer"
    );
}

/// A `Vertical` split's seam runs horizontally, so its rail fades left to
/// right: the gradient follows the seam axis, never a fixed direction.
#[test]
fn a_horizontal_seam_fades_left_to_right() {
    let root = root_layer();
    let mut members = SplitMembers::default();
    let mut seam = placement(SplitDividerState::Hover, &[]);
    seam.orientation = SplitOrientation::Vertical;
    seam.handle_rect = Rect::new(20.0, 394.0, 960.0, 12.0);
    seam.visible_rects = vec![seam.handle_rect];
    members.present(
        &root,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        SpaceId(1),
        std::slice::from_ref(&seam),
        InteractionPresentationSpec::default(),
    );
    let rail = rails(&root).pop().expect("one rail strip");
    assert_eq!(
        (rail.startPoint(), rail.endPoint()),
        (CGPoint::new(0.0, 0.5), CGPoint::new(1.0, 0.5)),
        "a horizontal seam fades along its width"
    );
}
