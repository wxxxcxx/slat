//! Visible-frame convergence: settlement samples, declarative placement,
//! hidden-visible edges and drift rules. Split from `engine.rs` to keep the
//! production file inside the shape limit.

use super::*;
use std::collections::BTreeSet;

impl<P: Platform> Engine<P> {
    pub(super) fn record_observed_frames(&mut self, frames: &[FrameSample]) {
        let mut present: BTreeMap<PlatformWindow, Option<Rect>> = BTreeMap::new();
        let mut observed = BTreeMap::new();
        for sample in frames {
            present.insert(sample.window, sample.visible_frame);
            if let Some(frame) = sample.visible_frame {
                observed.insert(sample.window, frame);
                self.invisible_windows.remove(&sample.window);
            } else {
                self.invisible_windows.insert(sample.window);
            }
        }
        for (window, frame) in &observed {
            self.last_observed.insert(*window, *frame);
        }
        // Adopt Floating external moves and report Tiled drift once per new or
        // changed deviation (ledger-owned anti-churn).
        let pending: BTreeSet<PlatformWindow> =
            self.confirmer.pending_window_ids().into_iter().collect();
        for (window, frame) in &observed {
            if !pending.contains(window) {
                let _ = self.ledger.diff_window(*window, *frame, false);
            }
        }
        let settled = self.confirmer.advance_visible_frames(&present);
        for item in &settled {
            let fallback = desired_ledger_kind(self.ledger.entry(item.window), None);
            self.ledger
                .record_settled(item.window, item.outcome, fallback);
        }
        self.unreported_settled.extend(settled);
    }

    /// Ledger entries disappear only when the desired membership drops a
    /// handle; a missing `observe_frames` answer stops confirmation alone.
    pub(super) fn retain_desired_membership(&mut self, desired_ids: &BTreeSet<PlatformWindow>) {
        self.ledger.retain_windows(desired_ids);
        self.hidden_windows.retain(|id| desired_ids.contains(id));
        self.invisible_windows
            .retain(|id| desired_ids.contains(id) || self.confirmer.is_pending(*id));
        self.last_desired_targets
            .retain(|id, _| desired_ids.contains(id));
        self.last_desired_writes
            .retain(|id, _| desired_ids.contains(id));
        self.placed_targets.retain(|id, _| desired_ids.contains(id));
        self.placed_writes.retain(|id, _| desired_ids.contains(id));
        self.last_observed.retain(|id, _| desired_ids.contains(id));
        for window in self.timeline.active_windows() {
            if !desired_ids.contains(&window) {
                self.timeline.forget(window);
                self.timeline_before.remove(&window);
                self.timeline_kinds.remove(&window);
                self.timeline_writes.remove(&window);
            }
        }
        for window in self.confirmer.pending_window_ids() {
            if !desired_ids.contains(&window) {
                self.confirmer.forget(window);
            }
        }
    }

    pub(super) fn apply_desired_window(&mut self, window: &DesiredWindow, now: Instant) {
        let handle = window.id;
        if window.visibility == DesiredVisibility::Hidden {
            self.hide_desired_window(handle);
            return;
        }
        if self.hidden_windows.remove(&handle) {
            let current = self
                .last_observed
                .get(&handle)
                .copied()
                .or_else(|| self.ledger.entry(handle).map(|entry| entry.frame))
                .unwrap_or(window.frame);
            self.platform.show(handle, current);
            self.last_desired_targets.remove(&handle);
            self.last_desired_writes.remove(&handle);
        }
        let kind = ledger_kind_for(window);
        let target = window.frame;
        let write = window.write;
        let legs_pending = !window.write_legs.is_empty();
        let target_changed = self.last_desired_targets.insert(handle, target) != Some(target);
        let write_changed = self.last_desired_writes.insert(handle, write) != Some(write);
        let desired_changed = target_changed || write_changed || legs_pending;
        if target_changed || write_changed {
            self.ledger.clear_drift_suppression(handle);
        }
        if self.timeline.is_active(handle) {
            if self.timeline.target(handle) != Some(target) {
                let from = self.timeline.frame_at(handle, now).unwrap_or(target);
                self.timeline.begin(handle, from, target, now);
                self.placed_targets.insert(handle, target);
                self.placed_writes.insert(handle, write);
            }
            self.timeline_writes.insert(handle, write);
            return;
        }
        if !legs_pending
            && self.placed_targets.get(&handle) == Some(&target)
            && self.placed_writes.get(&handle) == Some(&write)
            && self.confirmer.is_pending(handle)
        {
            return;
        }
        let observed = self
            .last_observed
            .get(&handle)
            .copied()
            .or_else(|| self.ledger.entry(handle).map(|entry| entry.frame))
            .or_else(|| self.sample_current_frame(handle));
        // The visible frame already matches the desired target: adopt it as
        // the settled entry without issuing a redundant place (for example a
        // window that was already aligned before the daemon started managing
        // it, or a Space rebuilt at an unchanged frame).
        if !legs_pending
            && self.ledger.entry(handle).is_none()
            && observed.is_some_and(|sample| frames_close(sample, target))
        {
            let ledger_kind = ledger_kind_for(window);
            self.ledger
                .seed_if_absent(handle, ProcessId(0), target, ledger_kind);
            self.placed_targets.insert(handle, target);
            self.placed_writes.insert(handle, write);
            return;
        }
        let mut stable_reissue_before = None;
        if let Some(entry) = self.ledger.entry(handle).copied()
            && !legs_pending
        {
            if entry.last_outcome == "stable"
                && self.placed_targets.get(&handle) == Some(&target)
                && !frames_close(entry.frame, target)
            {
                // A stable deviation only ends this write round. Re-issuing
                // the same target every tick would fight the application's
                // clamp; wait for the sample, the target, or a manual
                // reconcile to change.
                let sample_changed = self
                    .last_observed
                    .get(&handle)
                    .is_some_and(|sample| !frames_close(*sample, entry.frame));
                if !sample_changed && !self.force_recheck {
                    return;
                }
                // A re-issued write starts from the previously confirmed
                // stable frame, so the observed changed sample can settle
                // again instead of reading as an unapplied write.
                stable_reissue_before = Some(entry.frame);
            }
            if window.kind == DesiredWindowKind::Floating
                && !desired_changed
                && self
                    .last_observed
                    .get(&handle)
                    .is_some_and(|sample| !frames_close(*sample, target))
            {
                // Floating accepts an external user move; the ledger already
                // adopted the observed frame.
                return;
            }
            if frames_close(entry.frame, target)
                && self
                    .last_observed
                    .get(&handle)
                    .is_none_or(|sample| frames_close(*sample, target))
            {
                return;
            }
        }
        let from = stable_reissue_before.or(observed).unwrap_or(target);
        if self.config.timeline.duration.is_zero() {
            if legs_pending {
                self.issue_write_legs(
                    handle,
                    target,
                    Phase::Arrived,
                    window.constrain,
                    Some(from),
                    kind,
                    write,
                    &window.write_legs,
                );
            } else {
                self.place(
                    handle,
                    target,
                    Phase::Arrived,
                    window.constrain,
                    Some(from),
                    kind,
                    write,
                );
            }
            self.placed_targets.insert(handle, target);
            self.placed_writes.insert(handle, write);
        } else {
            self.timeline_before.insert(handle, from);
            self.timeline_kinds.insert(handle, kind);
            self.timeline_writes.insert(handle, write);
            self.timeline.begin(handle, from, target, now);
            self.placed_targets.insert(handle, target);
            self.placed_writes.insert(handle, write);
            self.confirmer_note(handle, kind);
        }
    }

    fn hide_desired_window(&mut self, handle: PlatformWindow) {
        if !self.hidden_windows.insert(handle) {
            return;
        }
        self.timeline.forget(handle);
        self.timeline_before.remove(&handle);
        self.timeline_kinds.remove(&handle);
        self.timeline_writes.remove(&handle);
        self.confirmer.forget(handle);
        self.placed_targets.remove(&handle);
        self.placed_writes.remove(&handle);
        self.last_desired_targets.remove(&handle);
        self.last_desired_writes.remove(&handle);
        self.invisible_windows.remove(&handle);
        self.platform.hide(handle);
    }
}
