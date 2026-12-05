//! Split Divider hover reveal and occlusion (`.scratch/split-divider/spec.md`).
//!
//! The state machine is domain data ([`SplitDividerHover`]): pointer membership
//! in, painted state out, with a 0 ms enter and a 120 ms exit. This presenter is
//! the daemon half — it turns the window stack into the hot zone's occluder
//! list, keeps one machine per divider, and fails closed when the stack cannot
//! be read. The one rule it enforces beyond the machine: only hot-zone pixels
//! the stack leaves visible reveal, take the resize cursor, or accept a click.

use super::present::HandleFrameReading;
use super::slot::{occludes_below_normal_carrier, occludes_dragging_carrier};
use spool_domain::{
    NodeId, Point, ProcessId, Rect, SpaceId, SplitDividerHover, SplitDividerState,
    SplitHandlePlacement,
};
use std::collections::BTreeMap;
use std::time::Instant;

/// A divider's hover key. Geometry is deliberately absent: a divider that
/// moves under a still pointer keeps its verdict, and one that vanished is
/// dropped by the next prune.
type DividerKey = (NodeId, usize);

fn key_of(placement: &SplitHandlePlacement) -> DividerKey {
    (placement.split_id, placement.left_child_index)
}

/// The outcome of one verdict pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DividerUpdate {
    /// A divider's painted state changed: the caller re-presents the handles.
    pub(crate) changed: bool,
    /// The window stack was unreadable and this is the episode's first read:
    /// report one diagnostic.
    pub(crate) unreadable_episode_started: bool,
}

/// One divider's machine plus the last verdict fed into it. Re-feeding an
/// unchanged verdict would restart the exit deadline on every tick, so the
/// verdict is only delivered when it actually flips.
#[derive(Debug, Default)]
struct DividerEntry {
    hover: SplitDividerHover,
    inside: Option<bool>,
}

/// The daemon's Split Divider hover state.
#[derive(Debug)]
pub(crate) struct SplitDividerPresenter {
    /// One entry per divider: only the pointer's divider may hover, but every
    /// divider keeps its own exit deadline.
    hovers: BTreeMap<DividerKey, DividerEntry>,
    /// Hot-zone occluders in the WindowServer's front-to-back order, cached
    /// until a recompute trigger marks them stale.
    occluders: Vec<Rect>,
    /// The occluders that still clip a divider the pointer is *dragging*: the
    /// tiled windows do not get a layout write until the release (ADR-0044 §6),
    /// so their stale Normal-layer rectangles sit over the seam the drag just
    /// moved. Subtracting them would blank the line mid-gesture; only floating
    /// windows keep clipping it.
    drag_occluders: Vec<Rect>,
    /// The last point judged, so a recompute re-judges it without waiting for
    /// the next pointer event.
    last_point: Option<Point>,
    /// A recompute trigger fired (layout pass, window-stack fact, session
    /// window poll): the occluder list is one event stale.
    dirty: bool,
    /// Whether the last judged point was inside some divider's visible hot
    /// zone. A window that slides over that point must hide the divider at
    /// once, unlike the pointer walking off it, which keeps the exit delay.
    engaged: bool,
    /// The last read failed: every divider fails closed — no reveal, no cursor,
    /// no click — until a read succeeds.
    unreadable: bool,
    /// One diagnostic per outage episode.
    reported_unreadable: bool,
    /// The Space the verdicts belong to. Hover is a pointer fact about one
    /// Space's dividers and never survives a switch: the new Space's dividers
    /// can reuse a `(split, index)` key, so a carried verdict would paint a
    /// line the pointer never visited.
    space: Option<SpaceId>,
}

impl Default for SplitDividerPresenter {
    fn default() -> Self {
        Self {
            hovers: BTreeMap::new(),
            occluders: Vec::new(),
            drag_occluders: Vec::new(),
            last_point: None,
            engaged: false,
            // The first judgement must read the stack, never trust an empty
            // default that would read as "nothing occludes anything".
            dirty: true,
            unreadable: false,
            reported_unreadable: false,
            space: None,
        }
    }
}

impl SplitDividerPresenter {
    /// A recompute trigger fired (window-stack fact, the session-window poll, a
    /// completed layout pass): the occluder list is one event stale.
    pub(crate) fn mark_diff_dirty(&mut self) {
        self.dirty = true;
    }

    /// Whether a tick has a judged point to re-judge. Without one the tick
    /// only refreshes occluders and advances deadlines, so the caller does not
    /// enumerate displays for placements nobody judges.
    pub(crate) fn needs_placements(&self) -> bool {
        self.last_point.is_some()
    }

    /// Whether any divider holds a verdict. A cancelled gesture that held none
    /// has nothing to retract, so the caller skips the re-delivery.
    pub(crate) fn has_state(&self) -> bool {
        !self.hovers.is_empty()
    }

    /// The pointer fact arrived: judge every divider and feed its machine.
    pub(crate) fn pointer_moved<R: HandleFrameReading>(
        &mut self,
        space: SpaceId,
        point: Point,
        placements: &[SplitHandlePlacement],
        reader: &R,
        now: Instant,
    ) -> DividerUpdate {
        self.enter_space(space);
        let mut update = self.refresh(reader);
        self.last_point = Some(point);
        update.changed |= self.judge(point, placements, now);
        update
    }

    /// The engine-loop boundary: re-judge the pointer when a recompute trigger
    /// fired (a window slid over the seam under a still pointer), prune
    /// vanished dividers, then advance the exit deadlines.
    ///
    /// `fresh_point` is the pointer location read on this tick. A hover verdict
    /// that never hears the matching `MouseMoved` (the event was coalesced, or
    /// it landed on another application) would otherwise stay painted forever:
    /// re-judging the pointer that actually is where it is turns the missing
    /// event into the same `Leave` that starts the exit debounce.
    pub(crate) fn tick<R: HandleFrameReading>(
        &mut self,
        space: SpaceId,
        placements: Option<&[SplitHandlePlacement]>,
        fresh_point: Option<Point>,
        reader: &R,
        now: Instant,
    ) -> DividerUpdate {
        // A Space switch is itself a reset: nothing carries over to re-judge or
        // to advance, and the dropped verdict asks the caller to re-present so
        // the lines the pointer left behind stop painting their old alpha. The
        // occluder list is still refreshed below — the new Space's dividers
        // are judged against the same window stack from the first event on.
        let switched = self.space != Some(space);
        if switched {
            let dropped = !self.hovers.is_empty();
            self.reset();
            self.space = Some(space);
            let mut update = self.refresh(reader);
            update.changed |= dropped;
            return update;
        }
        let mut update = self.refresh(reader);
        if let Some(placements) = placements {
            if let Some(point) = fresh_point {
                self.last_point = Some(point);
            }
            if let Some(point) = self.last_point {
                update.changed |= self.judge(point, placements, now);
            }
            self.prune(placements);
        }
        update.changed |= self.advance(now);
        update
    }

    /// The painted state of `placement`: `Idle` when the divider has no machine
    /// yet, which is also the geometry producer's default.
    pub(crate) fn state_for(&self, placement: &SplitHandlePlacement) -> SplitDividerState {
        self.hovers
            .get(&key_of(placement))
            .map_or(SplitDividerState::Idle, |entry| entry.hover.state())
    }

    /// The hot-zone pixels the current window stack leaves reachable for
    /// `placement`, in the WindowServer's front-to-back order. Empty whenever
    /// the stack is unreadable: a divider nobody could measure reveals
    /// nothing and shapes nothing.
    ///
    /// This is the one place the difference is computed; the presenter stamps
    /// it onto the placement before delivery (ADR-0045 §3), so the Overlay
    /// paints exactly the pixels the daemon judged reachable.
    pub(crate) fn visible_rects_for(&self, placement: &SplitHandlePlacement) -> Vec<Rect> {
        if self.unreadable {
            return Vec::new();
        }
        if self.state_for(placement) == SplitDividerState::Dragging {
            return placement.visible_rects_against(&self.drag_occluders);
        }
        placement.visible_rects_against(&self.occluders)
    }

    /// Whether `point` lands on a hot-zone pixel of `placement` the window stack
    /// leaves visible, i.e. whether the divider may take the resize cursor or
    /// accept a press. `false` whenever the stack is unreadable.
    pub(crate) fn reveals_at(&self, placement: &SplitHandlePlacement, point: Point) -> bool {
        self.visible_rects_for(placement)
            .iter()
            .any(|rect| rect.contains(point))
    }

    /// The drag began (`true`) or ended (`false`) on `placement`. A finished
    /// drag drops to `Idle`; the caller re-feeds the pointer so a pointer still
    /// on the seam returns to `Hover`.
    ///
    /// The cached membership is dropped on both edges: a drag overwrites the
    /// painted state, so the next `judge` must re-feed the machine even though
    /// the pointer never left. Without this, a press and release on a revealed
    /// divider would be skipped as "membership unchanged" and the line would
    /// stay `Idle` instead of returning to `Hover`.
    pub(crate) fn set_dragging(
        &mut self,
        placement: &SplitHandlePlacement,
        dragging: bool,
    ) -> bool {
        let entry = self.hovers.entry(key_of(placement)).or_default();
        let before = entry.hover.state();
        entry.hover.set_dragging(dragging);
        entry.inside = None;
        entry.hover.state() != before
    }

    /// Space switch, pause, tiling-off, a hidden handle: hover is a pointer fact
    /// about one divider and never survives the context that produced it.
    pub(crate) fn reset(&mut self) {
        self.hovers.clear();
        self.last_point = None;
        self.engaged = false;
        self.space = None;
    }

    /// Adopt `space`, dropping the previous Space's verdicts. Cheap when the
    /// Space is unchanged, which is the common case on every pointer event.
    fn enter_space(&mut self, space: SpaceId) {
        if self.space != Some(space) {
            self.hovers.clear();
            self.last_point = None;
            self.engaged = false;
            self.space = Some(space);
        }
    }

    /// Re-read the occluder list when a trigger fired. An unreadable stack
    /// clears every verdict now (the exit delay must not keep a covered divider
    /// painted) and reports one diagnostic per episode.
    fn refresh<R: HandleFrameReading>(&mut self, reader: &R) -> DividerUpdate {
        if !self.dirty {
            return DividerUpdate::default();
        }
        self.dirty = false;
        match reader.handle_hit_test_order() {
            Ok(windows) => {
                let own_process = ProcessId(std::process::id() as i32);
                let occluders = windows
                    .iter()
                    .filter(|window| occludes_below_normal_carrier(window, own_process))
                    .filter_map(|window| window.cg_bounds)
                    .collect::<Vec<_>>();
                let drag_occluders = windows
                    .iter()
                    .filter(|window| occludes_dragging_carrier(window, own_process))
                    .filter_map(|window| window.cg_bounds)
                    .collect::<Vec<_>>();
                let stack_moved = occluders != self.occluders;
                let drag_moved = drag_occluders != self.drag_occluders;
                self.occluders = occluders;
                self.drag_occluders = drag_occluders;
                self.unreadable = false;
                self.reported_unreadable = false;
                // A window that covered the divider the pointer is on hides it
                // now, not after the exit delay: the divider is behind that
                // window and its pixels are no longer reachable.
                // A drag owns the pointer and its own painted state until it
                // ends: a stack fact that moves under the seam may clip the
                // line (the drag occluders were just refreshed), never drop the
                // highlight the user is holding.
                let covered = stack_moved && self.engaged && !self.dragging();
                if covered {
                    self.hovers.clear();
                    self.engaged = false;
                }
                // A dragging divider paints the drag occluders, so a floating
                // window that started clipping it must repaint even though no
                // verdict flipped.
                DividerUpdate {
                    changed: covered || (drag_moved && self.dragging()),
                    unreadable_episode_started: false,
                }
            }
            Err(_) => {
                self.occluders.clear();
                self.drag_occluders.clear();
                self.unreadable = true;
                // Clear every verdict now: the exit delay must not keep a
                // divider painted for a stack nobody could read.
                let changed = !self.hovers.is_empty();
                self.hovers.clear();
                self.engaged = false;
                let first = !std::mem::replace(&mut self.reported_unreadable, true);
                DividerUpdate {
                    changed,
                    unreadable_episode_started: first,
                }
            }
        }
    }

    fn judge(&mut self, point: Point, placements: &[SplitHandlePlacement], now: Instant) -> bool {
        let mut changed = false;
        let mut engaged = false;
        for placement in placements {
            let inside = self.reveals_at(placement, point);
            engaged |= inside;
            let entry = self.hovers.entry(key_of(placement)).or_default();
            if entry.inside == Some(inside) {
                continue;
            }
            entry.inside = Some(inside);
            let before = entry.hover.state();
            entry.hover.pointer_moved(inside, now);
            changed |= entry.hover.state() != before;
        }
        self.engaged = engaged;
        changed
    }

    /// Whether any divider is currently painted `Dragging`.
    fn dragging(&self) -> bool {
        self.hovers
            .values()
            .any(|entry| entry.hover.state() == SplitDividerState::Dragging)
    }

    fn advance(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for entry in self.hovers.values_mut() {
            let before = entry.hover.state();
            entry.hover.advance(now);
            changed |= entry.hover.state() != before;
        }
        changed
    }

    fn prune(&mut self, placements: &[SplitHandlePlacement]) {
        self.hovers
            .retain(|key, _| placements.iter().any(|placement| key_of(placement) == *key));
    }
}

#[cfg(test)]
#[path = "divider_tests.rs"]
mod tests;
