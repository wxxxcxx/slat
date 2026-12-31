//! The one shared window-stack occlusion snapshot (`.scratch/overlay-reveal/spec.md` Q7).
//!
//! One `handle_hit_test_order` read serves both Overlay members: the same
//! window list is filtered twice, once for the pixels a *resting* pointer sees
//! (`normal_occluders`) and once for the pixels a *dragging* pointer sees
//! (`drag_occluders`, ADR-0044 §6). A member never reads the stack itself.
//! Between triggers the snapshot is served from cache; a trigger is the
//! caller's single `mark_stack_dirty`, never a poll.

use super::geometry::{occludes_below_normal_carrier, occludes_dragging_carrier};
use super::read::HandleFrameReading;
use slat_platform_api::legacy::{ProcessId, Rect};

/// The one diagnostic message an unreadable window stack reports
/// (`.scratch/overlay-reveal/spec.md` Q7).
pub(crate) const UNREADABLE_MESSAGE: &str = "overlay reveal visibility unreadable";

/// The shared occluder snapshot: cached geometry plus the unreadable episode
/// bookkeeping that makes one outage report exactly one line.
#[derive(Debug, Default)]
pub(super) struct OccluderSnapshot {
    /// Occluder bounds for a resting pointer, in the WindowServer's
    /// front-to-back order.
    normal: Vec<Rect>,
    /// Occluder bounds that still clip a control the pointer is dragging.
    drag: Vec<Rect>,
    /// Set by [`OccluderSnapshot::mark_dirty`]; the next `refresh` re-reads.
    dirty: bool,
    /// The last read failed: every member fails closed until a read succeeds.
    unreadable: bool,
    /// One diagnostic per outage episode.
    reported_unreadable: bool,
}

impl OccluderSnapshot {
    /// The first judgement must read the stack, never trust an empty default
    /// that would read as "nothing occludes anything".
    pub(super) fn new() -> Self {
        Self {
            normal: Vec::new(),
            drag: Vec::new(),
            dirty: true,
            unreadable: false,
            reported_unreadable: false,
        }
    }

    /// A recompute trigger fired (window-stack fact, session-window poll, a
    /// completed layout pass): the snapshot is one event stale.
    pub(super) fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub(super) fn normal(&self) -> &[Rect] {
        &self.normal
    }

    pub(super) fn drag(&self) -> &[Rect] {
        &self.drag
    }

    pub(super) const fn unreadable(&self) -> bool {
        self.unreadable
    }

    /// Re-read the stack once when a trigger fired. An unreadable stack clears
    /// both cached lists and returns the episode's one diagnostic signal; a
    /// readable read ends the episode and returns `false`.
    pub(super) fn refresh<R: HandleFrameReading>(&mut self, reader: &R) -> bool {
        if !self.dirty {
            return false;
        }
        self.dirty = false;
        match reader.handle_hit_test_order() {
            Ok(windows) => {
                let own_process = ProcessId(std::process::id() as i32);
                self.normal = windows
                    .iter()
                    .filter(|window| occludes_below_normal_carrier(window, own_process))
                    .filter_map(|window| window.cg_bounds)
                    .collect();
                self.drag = windows
                    .iter()
                    .filter(|window| occludes_dragging_carrier(window, own_process))
                    .filter_map(|window| window.cg_bounds)
                    .collect();
                self.unreadable = false;
                self.reported_unreadable = false;
                false
            }
            Err(_) => {
                self.normal.clear();
                self.drag.clear();
                self.unreadable = true;
                !std::mem::replace(&mut self.reported_unreadable, true)
            }
        }
    }
}
