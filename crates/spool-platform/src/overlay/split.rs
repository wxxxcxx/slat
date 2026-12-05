//! The Split Divider (调比分割线) members of one Overlay panel.
//!
//! ADR-0045 moved the divider from the resident Underlay band to the Floating
//! Overlay: the Underlay sits below normal windows, so a neighbouring window's
//! resize edge won the click, and a divider drawn there was occluded by the very
//! windows it separates. On the Overlay the line draws above them instead, which
//! is why the paint must be cut to the reachable pixels — the divider is never
//! drawn over a window that covers it.
//!
//! Everything here is AppKit-free reasoning about *which* layers exist and what
//! they carry; [`super::window`] owns the panel, the geometry funnel and the
//! single input-shape install path. Three rules follow from the spec:
//!
//! * An `Idle` divider keeps no layer at all, so it cannot insulate a click
//!   from the window it covers (`.scratch/split-divider/spec.md`).
//! * A revealed divider paints one strip per reachable run of its line, so a
//!   covered section is simply absent.
//! * Only a revealed divider's reachable pixels join the input shape; the hot
//!   zone of a divider nobody revealed stays click-through.

use super::divider::{line_thickness, paint, painted_segments, visible_segments};
use super::facts::OverlaySplitDividerFacts;
use super::panel::{engine_layer_frame, place_layer};
use crate::interaction_input;
use crate::presentation;
use objc2::rc::Retained;
use objc2_quartz_core::{CALayer, CATransaction};
use spool_domain::{InteractionPresentationSpec, Rect, SpaceId, SplitHandlePlacement};
use std::collections::BTreeMap;

/// One boundary of a Space's container tree. Geometry is deliberately absent:
/// a divider that moves under a still pointer keeps its layers, and one that
/// vanished is dropped by the next presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SplitHandleKey {
    pub(super) split_id: spool_domain::NodeId,
    pub(super) left_child_index: usize,
}

impl SplitHandleKey {
    fn of(placement: &SplitHandlePlacement) -> Self {
        Self {
            split_id: placement.split_id,
            left_child_index: placement.left_child_index,
        }
    }
}

/// The resident layers of one divider: one straight strip per reachable run of
/// its painted line.
///
/// A single layer cannot express "paint here, but not there", and this crate
/// has no path-based clip layer in use, so the strips are the clip: a covered
/// middle section has no strip to draw.
struct DividerMember {
    placement: SplitHandlePlacement,
    strips: Vec<Retained<CALayer>>,
}

impl DividerMember {
    fn shows_nothing(&self) -> bool {
        self.strips.is_empty()
    }
}

/// Every Split Divider this Overlay panel carries.
#[derive(Default)]
pub(super) struct SplitMembers {
    /// The Space the members belong to. A different Space's dividers must not
    /// reuse this panel: their coordinates belong to another display.
    space: Option<SpaceId>,
    members: BTreeMap<SplitHandleKey, DividerMember>,
}

impl SplitMembers {
    /// Present `placements` onto `root`. `display_frame` is the panel's engine
    /// frame, needed because the layer frames are window-local.
    ///
    /// Reuse rules match the rest of the overlay: a boundary keeps its strips
    /// across a presentation so a moving seam does not rebuild its layers, and
    /// a boundary that vanished drops them.
    pub(super) fn present(
        &mut self,
        root: &Retained<CALayer>,
        display_frame: Rect,
        space: SpaceId,
        placements: &[SplitHandlePlacement],
        spec: InteractionPresentationSpec,
    ) {
        if self.space != Some(space) {
            self.clear();
            self.space = Some(space);
        }
        let z = spec.handle_layer_z;
        let divider = spec.split_divider;
        let mut next = BTreeMap::new();
        for placement in placements {
            let key = SplitHandleKey::of(placement);
            // An `Idle` divider keeps no layer and paints no pixel (ADR-0045
            // §4). The reachable run set is assumed empty while idle rather
            // than merely unpainted, so "no divider pixel at rest" is true by
            // construction and not only by opacity.
            let segments = painted_segments(placement, divider);
            let mut member = self.members.remove(&key).unwrap_or_else(|| DividerMember {
                placement: placement.clone(),
                strips: Vec::new(),
            });
            member.placement = placement.clone();
            // A strip is added or dropped only when the reachable run set
            // changes; a repaint of the same geometry keeps every layer. A
            // divider that went idle drops every strip here and grows them
            // back when it is revealed again. The dropped strips must leave
            // the layer tree first: `root.sublayers` keeps them alive, so a
            // bare `resize_with` shrink would leave the line drawn at its last
            // alpha forever.
            if member.strips.len() > segments.len() {
                Self::retire_strips(member.strips.drain(segments.len()..));
            }
            member
                .strips
                .resize_with(segments.len(), || interaction_input::divider_line_layer(z));
            for strip in &member.strips {
                if strip.zPosition() != z {
                    strip.setZPosition(z);
                }
            }
            Self::paint(&member, spec);
            Self::place(&member, display_frame, spec);
            // A duplicate key is the last way a strip could leave `members`
            // without leaving the tree: retire the member the map replaces.
            if let Some(replaced) = next.insert(key, member) {
                Self::retire_strips(replaced.strips);
            }
        }
        for (_, leftover) in std::mem::take(&mut self.members) {
            Self::retire_strips(leftover.strips);
        }
        for member in next.values() {
            for strip in &member.strips {
                if strip.superlayer().is_none() {
                    root.addSublayer(strip);
                }
            }
        }
        self.members = next;
    }

    /// Every reachable pixel a revealed divider owns, in engine space: the
    /// divider half of the panel's merged input shape (ADR-0045 §2).
    ///
    /// An `Idle` divider contributes nothing even when its reachable set is
    /// non-empty — the hot zone is inert until the pointer reveals it, so the
    /// panel keeps passing clicks through.
    pub(super) fn input_rects(&self) -> Vec<Rect> {
        revealed_hot_zones(self.members.values().map(|member| &member.placement))
    }

    /// The divider half of the panel's facts, or `None` when this panel
    /// carries no divider at all.
    pub(super) fn facts(&self) -> Option<OverlaySplitDividerFacts> {
        if self.members.is_empty() {
            return None;
        }
        let painted = self
            .members
            .values()
            .filter(|member| !member.shows_nothing())
            .count();
        Some(OverlaySplitDividerFacts {
            members: self.members.len(),
            painted,
            revealed: !self.input_rects().is_empty(),
        })
    }

    /// Drop every divider layer. Global pause, Space retirement and a disabled
    /// input shape all use this: a divider that cannot be shaped must not be
    /// drawn either, or it would cover a window it cannot let clicks through.
    pub(super) fn clear(&mut self) {
        for (_, member) in std::mem::take(&mut self.members) {
            Self::retire_strips(member.strips);
        }
        self.space = None;
    }

    /// Stand `strips` down: remove each layer from its superlayer, then let the
    /// `Vec` release it.
    ///
    /// Once a strip is added to the panel's `root`, the root's `sublayers`
    /// array is its strong owner — dropping the Rust `Retained` only decrements
    /// a reference count, so the layer would keep drawing at its last colour and
    /// alpha. Every path that drops a strip (a shrinking run set, a vanished
    /// boundary, a `clear`) goes through here, so "removed from the `Vec`" and
    /// "removed from the layer tree" are always the same event.
    fn retire_strips(strips: impl IntoIterator<Item = Retained<CALayer>>) {
        for strip in strips {
            strip.removeFromSuperlayer();
        }
    }

    /// Repaint the alpha and colour from the current spec. An `Idle` divider
    /// has no strips, so "invisible" and "absent" are the same state — the
    /// difference from the Underlay, which kept a resident transparent layer.
    fn paint(member: &DividerMember, spec: InteractionPresentationSpec) {
        let divider = spec.split_divider;
        let drawn = paint(member.placement.state, divider);
        let color = presentation::color(divider.color).colorWithAlphaComponent(drawn.alpha);
        let cg = color.CGColor();
        let radius = line_thickness(&member.placement, divider) / 2.0;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for strip in &member.strips {
            strip.setBackgroundColor(Some(&cg));
            // A line reads as a rounded seam: the round cap is half its width.
            strip.setCornerRadius(radius);
            strip.setOpacity(if drawn.visible { 1.0 } else { 0.0 });
            strip.setHidden(!drawn.visible);
        }
        CATransaction::commit();
    }

    fn place(member: &DividerMember, display_frame: Rect, spec: InteractionPresentationSpec) {
        let segments = visible_segments(&member.placement, spec.split_divider);
        for (strip, segment) in member.strips.iter().zip(segments) {
            place_layer(strip, engine_layer_frame(segment, display_frame));
        }
    }

    /// Re-place every member after the panel moved or resized. The strips are
    /// pinned to engine-space rectangles, so a frame change must re-express
    /// them instead of letting them slide with the panel.
    pub(super) fn reposition(&self, display_frame: Rect, spec: InteractionPresentationSpec) {
        for member in self.members.values() {
            Self::place(member, display_frame, spec);
        }
    }
}

/// The divider half of the panel's input shape: every reachable hot-zone pixel
/// of every divider that is currently revealed.
///
/// Pure, so the rule is testable without AppKit. An `Idle` divider contributes
/// nothing even when its reachable set is non-empty — the hot zone is inert
/// until the pointer reveals it, which is what keeps the panel click-through at
/// rest.
fn revealed_hot_zones<'a>(placements: impl Iterator<Item = &'a SplitHandlePlacement>) -> Vec<Rect> {
    placements
        .filter(|placement| placement.state.is_visible())
        .flat_map(|placement| placement.visible_rects.iter().copied())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{SplitMembers, revealed_hot_zones};
    use objc2::rc::Retained;
    use objc2_quartz_core::CALayer;
    use spool_domain::{
        InteractionPresentationSpec, NodeId, Rect, SpaceId, SplitDividerState,
        SplitHandlePlacement, SplitOrientation,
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
    /// divider strip once it has been added.
    fn root_layer() -> Retained<CALayer> {
        CALayer::new()
    }

    /// The layers a viewer would actually see, taken from `root.sublayers`
    /// rather than from the Rust `Vec` that `facts()` counts. The ghost bug
    /// lives exactly in the difference between the two.
    fn drawn_layers(root: &CALayer) -> usize {
        // SAFETY: the root is a test-created layer on this thread; nothing else
        // mutates its sublayers.
        unsafe { root.sublayers() }.map_or(0, |sublayers| sublayers.len())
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
    /// divider stands its strip down, so a second reveal shows one line instead
    /// of adding a second one next to the ghost of the first.
    #[test]
    fn an_idle_divider_retires_its_strips_from_the_layer_tree() {
        let root = root_layer();
        let mut members = SplitMembers::default();
        let reachable = [Rect::new(494.0, 25.0, 12.0, 750.0)];

        present(&mut members, &root, SplitDividerState::Hover, &reachable);
        assert_eq!(drawn_layers(&root), 1, "hover paints one strip");

        present(&mut members, &root, SplitDividerState::Idle, &reachable);
        assert_eq!(
            drawn_layers(&root),
            0,
            "idle must not leave a hover-coloured strip behind"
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

    /// A window sliding over the seam splits one run into two and merges it
    /// again without leaving `Hover`: the strip that stops painting must leave
    /// the tree too.
    #[test]
    fn a_shrinking_run_set_retires_the_dropped_strip() {
        let root = root_layer();
        let mut members = SplitMembers::default();
        let two_runs = [
            Rect::new(494.0, 25.0, 12.0, 300.0),
            Rect::new(494.0, 500.0, 12.0, 275.0),
        ];

        present(&mut members, &root, SplitDividerState::Hover, &two_runs);
        assert_eq!(drawn_layers(&root), 2);
        present(
            &mut members,
            &root,
            SplitDividerState::Hover,
            &two_runs[..1],
        );
        assert_eq!(drawn_layers(&root), 1, "the merged run keeps one strip");
        present(&mut members, &root, SplitDividerState::Idle, &[]);
        assert_eq!(drawn_layers(&root), 0);
    }

    /// Both whole-member paths — a boundary that vanished from the presentation
    /// and an explicit `clear` — stand their strips down as well.
    #[test]
    fn a_vanished_boundary_and_a_clear_retire_their_strips() {
        let root = root_layer();
        let mut members = SplitMembers::default();
        let reachable = [Rect::new(494.0, 25.0, 12.0, 750.0)];

        present(&mut members, &root, SplitDividerState::Hover, &reachable);
        assert_eq!(drawn_layers(&root), 1);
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
        assert_eq!(drawn_layers(&root), 1);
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
        assert_eq!(drawn_layers(&root), 1);
        members.present(
            &root,
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            SpaceId(1),
            &[one_run, two_runs],
            spec,
        );
        assert_eq!(
            drawn_layers(&root),
            2,
            "the replaced member's strip must not stay on the root"
        );
    }
}
