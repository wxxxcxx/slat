use super::slot::{SlotHandleHover, occludes_below_normal_carrier};
use spool_domain::{
    Point, PointerReading, ProcessId, Rect, SlotDragHandlePlacement, Window, WindowReading,
};
use std::time::Instant;

/// The read seam the presenter needs: the window-stack hit-test order and the
/// pointer location. `EngineDesktop` supplies both; test fakes supply their
/// own, so the presenter never depends on the full desktop port.
pub(crate) trait HandleFrameReading {
    fn handle_hit_test_order(&self) -> Result<Vec<Window>, spool_domain::ReadError>;
    fn handle_pointer_location(&self) -> Result<Point, spool_domain::ReadError>;
}

impl<T> HandleFrameReading for T
where
    T: WindowReading + spool_domain::PointerReading,
{
    fn handle_hit_test_order(&self) -> Result<Vec<Window>, spool_domain::ReadError> {
        WindowReading::window_hit_test_order(self)
    }

    fn handle_pointer_location(&self) -> Result<Point, spool_domain::ReadError> {
        PointerReading::pointer_location(self)
    }
}

/// The outcome of a visible-difference refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandleRead {
    /// The difference was computed or served from cache; the placement is
    /// fully filled in.
    Ok,
    /// The window-stack enumeration was unreadable and this is the first
    /// refresh of the outage episode: report once.
    UnreadableEpisodeStarted,
    /// Unreadable, but the episode's diagnostic already fired.
    UnreadableEpisodeOngoing,
}

/// The daemon's Slot Drag Handle visibility presenter (ADR-0043 §2/§5).
///
/// One concept: what the current window stack leaves visible of the handle,
/// and whether the machine reveals it. It owns the per-handle hover state
/// (machine + cached difference + episode bookkeeping) and the expensive half
/// of the refresh — the hit-test-order read, the occluder filter, the visible
/// difference computation, and the fail-closed pointer read. The caller only
/// decides *when* to refresh and *where* the filled placement goes.
#[derive(Debug, Default)]
pub(crate) struct SlotHandlePresenter {
    hover: SlotHandleHover,
}

impl SlotHandlePresenter {
    /// A pointer fact arrived from the interaction path: feed the machine.
    pub(crate) fn pointer_moved(&mut self, point: Point, now: Instant) {
        self.hover.pointer_moved(point, now);
    }

    /// Whether a gesture acting at `point` lands on the handle: the machine
    /// has revealed it and the point lies in the visible difference.
    pub(crate) fn accepts_drag_at(&self, point: Point) -> bool {
        self.hover.presents() && self.hover.contains(point)
    }

    /// A recompute trigger fired (window-stack fact, session-window poll,
    /// layout pass): the cached difference is one event stale.
    pub(crate) fn mark_diff_dirty(&mut self) {
        self.hover.mark_diff_dirty();
    }

    /// The placement context ended (Space switch, pause, tiling-off, a hidden
    /// handle): drop machine state and cached difference.
    pub(crate) fn clear_context(&mut self) {
        self.hover.clear_context();
    }

    /// Whether the pointer currently rests on a window that must never carry
    /// a bar, so neither the reveal region nor the arm path counts.
    pub(crate) fn pointer_blocked(&self) -> bool {
        self.hover.pointer_blocked()
    }

    /// The pointer moved onto a window that owns the hover judgement but is
    /// not a tiled Slot (a floating window, a foreign window): the reveal
    /// region stops counting until the pointer leaves that window.
    pub(crate) fn set_pointer_blocked(&mut self, blocked: bool) {
        self.hover.set_pointer_blocked(blocked);
    }

    /// The engine-loop boundary advance (ADR-0043 §5): consume recompute
    /// marks, advance the machine through its debounce deadlines, and report
    /// whether the present/hide verdict flipped (the re-presentation trigger).
    pub(crate) fn advance(&mut self, now: Instant) -> bool {
        if self.hover.take_diff_dirty() {
            // Force the next recompute of the visible difference; the machine
            // state survives because a recompute is a geometry fact, not a
            // pointer-context reset.
            self.hover.clear_observed();
        }
        self.hover.advance(now);
        self.hover.take_verdict_flip()
    }

    /// Fill `placement`'s visible difference and reveal verdict.
    ///
    /// A cached difference that is still fresh is reused; otherwise the
    /// window stack is re-read. An unreadable pointer reads as outside, and
    /// an unreadable stack fails closed to an empty difference.
    pub(crate) fn refresh<R: HandleFrameReading>(
        &mut self,
        placement: &mut SlotDragHandlePlacement,
        reader: &R,
        now: Instant,
    ) -> HandleRead {
        if !self.hover.needs_recompute(placement) {
            placement.visible_rects = self.hover.visible_rects().to_vec();
            placement.revealed = self.hover.presents();
            return HandleRead::Ok;
        }
        let outcome = match self.visible_rects(placement.handle_rect, reader) {
            Some(rects) => {
                // An unreadable pointer reads as outside: without a pointer
                // fact the machine fails closed to hidden. Membership is
                // judged against the reveal region (`slot_rect ∪ rects`), not
                // the hit region: pointing at the Slot's content shows the
                // handle, while `accepts_drag_at` keeps insisting on the
                // handle's own reachable pixels.
                // A pointer resting on a window that must never carry a bar
                // (a floating window over the Slot) is not a reveal: the
                // window under the pointer owns the judgement (ADR-0043 §2).
                let pointer_inside = reader
                    .handle_pointer_location()
                    .map(|point| {
                        self.hover
                            .pointer_inside(point, Some(placement.slot_rect), &rects)
                    })
                    .unwrap_or(false);
                self.hover.adopt_region(rects, pointer_inside, now);
                self.hover.observe_placement(placement);
                self.hover.clear_unreadable_episode();
                HandleRead::Ok
            }
            None => {
                // The window-stack enumeration is unreadable: the old
                // difference must not survive silently. Fail closed to an
                // empty difference and diagnose once per outage episode.
                self.hover.adopt_region(Vec::new(), false, now);
                if self.hover.unreadable_reported() {
                    HandleRead::UnreadableEpisodeOngoing
                } else {
                    self.hover.mark_unreadable_reported();
                    HandleRead::UnreadableEpisodeStarted
                }
            }
        };
        placement.visible_rects = self.hover.visible_rects().to_vec();
        placement.revealed = self.hover.presents();
        outcome
    }

    /// Test seeding: adopt a visible difference directly.
    #[cfg(test)]
    pub(crate) fn adopt_region(&mut self, rects: Vec<Rect>, pointer_inside: bool, now: Instant) {
        self.hover.adopt_region(rects, pointer_inside, now);
    }

    /// Test consumption of the verdict flip.
    #[cfg(test)]
    pub(crate) fn take_verdict_flip(&mut self) -> bool {
        self.hover.take_verdict_flip()
    }

    /// The handle pixels the current window stack leaves visible: the hit
    /// rect minus every occluding window above the carrier (ADR-0043 §2).
    /// `None` means the enumeration itself was unreadable.
    fn visible_rects<R: HandleFrameReading>(
        &self,
        hit_rect: Rect,
        reader: &R,
    ) -> Option<Vec<Rect>> {
        let windows = reader.handle_hit_test_order().ok()?;
        let own_process = ProcessId(std::process::id() as i32);
        let occluders = windows
            .iter()
            .filter(|window| occludes_below_normal_carrier(window, own_process))
            .filter_map(|window| window.cg_bounds)
            .filter(|bounds| bounds.intersects(hit_rect))
            .collect::<Vec<_>>();
        Some(spool_domain::visible_rect_difference(hit_rect, &occluders))
    }
}
