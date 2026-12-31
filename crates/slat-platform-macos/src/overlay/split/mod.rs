//! The Split Divider (调比分割线) members of one Overlay panel.
//!
//! ADR-0045 moved the divider from the resident Underlay band to the Floating
//! Overlay: the Underlay sits below normal windows, so a neighbouring window's
//! resize edge won the click, and a divider drawn there was occluded by the very
//! windows it separates. On the Overlay the line draws above them instead, which
//! is why the paint must be cut to the reachable pixels — the divider is never
//! drawn over a window that covers it.
//!
//! A revealed divider is two shapes (`.scratch/split-handle-polish/spec.md`
//! §2.1): a rail line along the whole seam that fades out at both ends, and a
//! centred grip pill. The rail is one gradient strip per reachable run; the
//! pill is a single layer, shown only where its whole rect is reachable.
//!
//! Everything here is reasoning about *which* layers exist; [`super::divider`]
//! decides their geometry and colours as pure arithmetic, and
//! [`super::divider_paint`] maps those onto `CALayer`s. [`super::window`] owns
//! the panel, the geometry funnel and the single input-shape install path.
//! Three rules follow from the spec:
//!
//! * An `Idle` divider keeps no layer at all, so it cannot insulate a click
//!   from the window it covers (`.scratch/split-divider/spec.md`).
//! * A revealed divider paints one rail strip per reachable run of its line, so
//!   a covered section is simply absent.
//! * Only a revealed divider's reachable pixels join the input shape; the hot
//!   zone of a divider nobody revealed stays click-through.

use super::divider::{paint, painted_segments, pill_is_visible, pill_rect, visible_segments};
use super::divider_paint;
use super::facts::OverlaySplitDividerFacts;
use super::panel::{engine_layer_frame, place_layer};
use objc2::rc::Retained;
use objc2_quartz_core::{CAGradientLayer, CALayer};
use slat_platform_api::legacy::{InteractionPresentationSpec, Rect, SpaceId, SplitHandlePlacement};
use std::collections::BTreeMap;

/// One boundary of a Space's container tree. Geometry is deliberately absent:
/// a divider that moves under a still pointer keeps its layers, and one that
/// vanished is dropped by the next presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SplitHandleKey {
    pub(super) split_id: slat_platform_api::legacy::NodeId,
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

/// The resident layers of one divider: one gradient strip per reachable run
/// of its rail, plus the centred grip pill.
///
/// A single layer cannot express "paint here, but not there", and this crate
/// has no path-based clip layer in use, so the strips are the clip: a covered
/// middle section has no strip to draw.
struct DividerMember {
    placement: SplitHandlePlacement,
    strips: Vec<Retained<CAGradientLayer>>,
    /// Created at the first reveal and kept across a presentation: a covered
    /// seam centre only hides it, so a window sliding off the seam brings the
    /// pill back without a rebuild.
    pill: Option<Retained<CALayer>>,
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
                pill: None,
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
                .resize_with(segments.len(), || divider_paint::rail_layer(z));
            for strip in &member.strips {
                if strip.zPosition() != z {
                    strip.setZPosition(z);
                }
            }
            Self::paint(&mut member, spec);
            Self::place(&member, display_frame, spec);
            // A duplicate key is the last way a layer could leave `members`
            // without leaving the tree: retire the member the map replaces.
            if let Some(replaced) = next.insert(key, member) {
                Self::retire_member(replaced);
            }
        }
        for (_, leftover) in std::mem::take(&mut self.members) {
            Self::retire_member(leftover);
        }
        for member in next.values() {
            for strip in &member.strips {
                if strip.superlayer().is_none() {
                    root.addSublayer(strip);
                }
            }
            if let Some(pill) = &member.pill
                && pill.superlayer().is_none()
            {
                root.addSublayer(pill);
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
            Self::retire_member(member);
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
    fn retire_strips(strips: impl IntoIterator<Item = Retained<CAGradientLayer>>) {
        for strip in strips {
            strip.removeFromSuperlayer();
        }
    }

    /// Retire a member's every layer, pill included, through the one exit every
    /// whole-member path shares.
    fn retire_member(member: DividerMember) {
        Self::retire_strips(member.strips);
        if let Some(pill) = member.pill {
            pill.removeFromSuperlayer();
        }
    }

    /// Repaint the rail and the pill from the current state. An `Idle` divider
    /// owns no layer at all, pill included (ADR-0045 §4): the pill is created
    /// at the first reveal, and a reveal whose every run is covered shows no
    /// pill either — the grip never floats over a covering window.
    fn paint(member: &mut DividerMember, spec: InteractionPresentationSpec) {
        let placement = member.placement.clone();
        let on_seam = pill_is_visible(&placement, spec.split_divider);
        if on_seam && member.pill.is_none() {
            member.pill = Some(divider_paint::pill_layer(spec.handle_layer_z));
        }
        if !on_seam {
            // Stand the pill down rather than hide it: "removed from the tree"
            // and "not on screen" must stay the same event, as for the strips.
            if let Some(pill) = member.pill.take() {
                pill.removeFromSuperlayer();
            }
        }
        let Some(pill) = &member.pill else {
            return;
        };
        divider_paint::paint(
            &member.strips,
            pill,
            &placement,
            paint(placement.state, spec.split_divider),
        );
    }

    fn place(member: &DividerMember, display_frame: Rect, spec: InteractionPresentationSpec) {
        let segments = visible_segments(&member.placement, spec.split_divider);
        for (strip, segment) in member.strips.iter().zip(segments) {
            place_layer(strip, engine_layer_frame(segment, display_frame));
        }
        if let Some(pill) = &member.pill {
            let pill_frame = engine_layer_frame(
                pill_rect(&member.placement, spec.split_divider),
                display_frame,
            );
            place_layer(pill, pill_frame);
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
mod tests;
