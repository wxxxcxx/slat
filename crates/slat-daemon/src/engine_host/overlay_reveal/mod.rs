//! Overlay Reveal: the single deep module for the Interaction Overlay members'
//! visibility verdicts (`.scratch/overlay-reveal/spec.md`, ticket 147/01).
//!
//! Before this module the daemon judged two overlay members in two parallel
//! shallow presenters (`SlotHandlePresenter` and `SplitDividerPresenter`), each
//! with its own state machine, its own occluder cache and its own unreadable
//! episode. Four things were duplicated or asymmetric: both presenters read the
//! window stack separately, the Slot drag froze only the Slot, the two context
//! resets were separate, and a flip-to-hidden with no fresh placement was
//! silently dropped.
//!
//! Here one module owns all of it:
//!
//! - [`stack::OccluderSnapshot`]: one `handle_hit_test_order` read derives both
//!   `normal_occluders` (a resting pointer) and `drag_occluders` (a dragging
//!   pointer), driven by one [`OverlayReveal::mark_stack_dirty`] and one
//!   `unreadable` episode (one `unreadable_episode_started` signal per outage).
//! - [`timing::RevealTiming`]: the shared `0ms` enter plus configurable exit
//!   lag (`SLOT_DRAG_HANDLE_EXIT_DELAY`, `SPLIT_DIVIDER_EXIT_DELAY`).
//! - [`slot::SlotMember`] and [`divider::DividerMember`]: the two concrete
//!   members. Their verdicts are independent and never overwrite each other
//!   (ADR-0045 §2), and a gesture on either one freezes the other's hover.
//! - [`OverlayReveal::reset_context`]: one reset for both members, the Space
//!   binding and `last_point`, keeping the Slot's `pointer_blocked` invariant.
//!
//! The module is pure process state: it holds no `InteractionOverlay` adapter
//! and writes nothing. Callers hand it the read seam
//! ([`HandleFrameReading`]), the injected clock, the current Space, the
//! placements and the gesture, and get a declarative [`RevealUpdate`] back.
//! Stamping the placements, painting, input shapes and diagnostics stay with
//! the caller.

mod divider;
#[cfg(test)]
mod divider_hover_tests;
mod geometry;
mod read;
mod reveal;
mod slot;
mod stack;
#[cfg(test)]
mod tests;
mod timing;

use divider::DividerKey;
use slat_platform_api::legacy::{SlotDragHandlePlacement, SpaceId, SplitHandlePlacement};

pub(crate) use reveal::OverlayReveal;
pub(crate) use stack::UNREADABLE_MESSAGE;

/// The explicit gesture the pointer is committed to. A gesture on either
/// member freezes the other member's hover: the pointer belongs to the drag,
/// not to a reveal nobody is looking at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Gesture {
    #[default]
    None,
    /// The Slot Drag gesture owns the pointer.
    SlotDrag,
    /// The Split Handle drag on `DividerKey` owns the pointer and paints
    /// `Dragging`.
    SplitHandleDrag(DividerKey),
}

impl Gesture {
    /// Whether a gesture owns the pointer. While it does, every member's hover
    /// is frozen: either the member itself is dragged, or the other member is.
    pub(crate) const fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }

    pub(crate) const fn dragging_divider(self) -> Option<DividerKey> {
        match self {
            Self::SplitHandleDrag(key) => Some(key),
            Self::None | Self::SlotDrag => None,
        }
    }

    /// The gesture a Split Handle drag on `placement` owns the pointer with.
    pub(crate) fn split_handle_drag(placement: &SplitHandlePlacement) -> Self {
        Self::SplitHandleDrag(divider::key_of(placement))
    }
}

/// Everything one verdict pass is about: the Space, the gesture, and the
/// members' current placements.
pub(crate) struct RevealContext<'a> {
    pub(crate) space: SpaceId,
    pub(crate) gesture: Gesture,
    /// The hovered tiled Slot's handle placement. `None` means this pass has
    /// no new placement; the cached verdict still advances and can flip to
    /// hidden.
    pub(crate) slot: Option<&'a mut SlotDragHandlePlacement>,
    /// This Space's dividers. `None` skips judging and pruning; an empty slice
    /// means every divider vanished.
    pub(crate) dividers: Option<&'a mut [SplitHandlePlacement]>,
}

/// The declarative result of one verdict pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RevealUpdate {
    pub(crate) slot: RevealChange,
    pub(crate) divider: RevealChange,
    /// The window stack read failed and this is the outage's first read:
    /// report one diagnostic per episode.
    pub(crate) unreadable_episode_started: bool,
}

impl RevealUpdate {
    /// Fold a second report into this one, strongest change winning.
    pub(crate) fn merge(&mut self, other: Self) {
        self.slot = self.slot.strongest(other.slot);
        self.divider = self.divider.strongest(other.divider);
        self.unreadable_episode_started |= other.unreadable_episode_started;
    }
}

/// What the caller must do with one member after a verdict pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum RevealChange {
    /// The member's verdict and geometry are unchanged: nothing to deliver.
    #[default]
    Unchanged,
    /// The member must be re-delivered/repainted with its current geometry.
    Present,
    /// The member must be hidden explicitly, even when the caller holds no new
    /// placement: a flip to hidden is never silently dropped.
    Hide,
}

/// The one verdict transition both members report: a presenting member that
/// changed geometry must be re-delivered, a presenting-to-hidden member must
/// be hidden explicitly, and everything else is quiet.
pub(crate) fn verdict_change(
    was_presenting: bool,
    presenting: bool,
    rects_changed: bool,
) -> RevealChange {
    if was_presenting && !presenting {
        RevealChange::Hide
    } else if presenting && (!was_presenting || rects_changed) {
        RevealChange::Present
    } else {
        RevealChange::Unchanged
    }
}

impl RevealChange {
    const fn rank(self) -> u8 {
        match self {
            Self::Unchanged => 0,
            Self::Present => 1,
            Self::Hide => 2,
        }
    }

    /// Combine two reports for one member. An explicit hide outranks a
    /// repaint: a member that must disappear cannot be reported as present.
    pub(crate) fn strongest(self, other: Self) -> Self {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }
}
