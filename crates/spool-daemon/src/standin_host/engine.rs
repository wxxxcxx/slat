use super::managed::{ManagedStandIns, platform_window_number};
use super::traits::EngineStandIns;
use crate::engine_host::ControlGrace;
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, LogicalWindowId, ProxyInventory, Rect, SnapshotTarget,
    StandIn, StandInContent, StandInLanding, StandInLandingFacts, StandInPresenter, StandInWrite,
    WindowId, WriteIntent, stand_in_landing,
};
use std::collections::{BTreeMap, BTreeSet};

impl EngineStandIns for ManagedStandIns {
    fn start(&mut self) {
        self.snapshots.start();
    }

    fn stop(&mut self) {
        self.snapshots.stop();
        self.presented_rects.clear();
        self.snapshot_targets.clear();
        self.active_worker_targets.clear();
        self.visible_windows.clear();
        self.last_screenshots.clear();
        self.capture_failure_reported.clear();
        self.blank_frame_reported.clear();
        self.modes.clear();
        self.transition_resize_parking_suppressed.clear();
        self.split_handle_follow_suppressed.clear();
        self.slot_drag_follow_suppressed.clear();
    }

    fn bind_identity(&mut self, logical: LogicalWindowId, surface: WindowId) {
        if let Some(previous) = self.surface_by_logical.insert(logical, surface)
            && previous != surface
        {
            self.logical_by_surface.remove(&previous);
        }
        self.logical_by_surface.insert(surface, logical);
    }

    fn rebind_surface(&mut self, logical: LogicalWindowId, new_surface: WindowId) {
        self.bind_identity(logical, new_surface);
    }

    fn unbind_identity(&mut self, logical: LogicalWindowId) {
        if let Some(surface) = self.surface_by_logical.remove(&logical) {
            self.logical_by_surface.remove(&surface);
        }
    }

    fn drain_events(&mut self) {
        for event in self.snapshots.drain_events() {
            let surface = event.window_id();
            let generation = event.generation();
            let Some(logical) = self.logical_for(surface) else {
                continue;
            };
            let Some((tracked_generation, _)) = self.snapshot_targets.get(&logical) else {
                continue;
            };
            if *tracked_generation != generation {
                continue;
            }
            if let SnapshotWorkerEvent::ResizeRequest { frame, .. } = event {
                if !self.visible_windows.contains(&logical) {
                    // Item #170 H2: the request still gets an answer. The
                    // worker pins `resize_requested` until it hears back, so a
                    // silently dropped request stops every later capture and
                    // the stand-in keeps its stale or missing content until a
                    // rebuild replaces the worker.
                    self.snapshots.resize_completed(
                        surface,
                        generation,
                        ResizeCompletion::Deferred,
                    );
                    continue;
                }
                if self.transition_resize_parking_suppressed.contains(&logical)
                    || self.split_handle_follow_suppressed.contains(&logical)
                    || self.slot_drag_follow_suppressed.contains(&logical)
                {
                    // An active presentation owns this window's frame: parking
                    // the real window now would write behind a drag the user
                    // holds (ADR-0040) or behind a transition timeline animat-
                    // ing its stand-in (ADR-0041). The request stays open — the
                    // worker keeps the old ratio and asks again on the next
                    // refresh — so the linkage resumes from live facts once the
                    // presentation ends.
                    let reason = "layoutTransition";
                    let message = "stand-in resize parking suppressed during layout transition";
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), surface.0.to_string());
                    fields.insert("reason".into(), reason.into());
                    self.diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Notice,
                        message,
                        fields,
                        BTreeMap::new(),
                    ));
                    self.snapshots.resize_completed(
                        surface,
                        generation,
                        ResizeCompletion::Deferred,
                    );
                    continue;
                }
                let completion = if self.control_grace.contains(logical) {
                    // A control action owns this window's frame until its
                    // grace period ends; parking it would undo a reveal. The
                    // request stays open: the worker keeps the old ratio and
                    // asks again on the next refresh.
                    ResizeCompletion::Deferred
                } else {
                    match self
                        .writer
                        .write(surface, WriteIntent::park_interactive(frame))
                    {
                        Ok(()) => ResizeCompletion::Completed,
                        Err(error) => ResizeCompletion::Refused(error.to_string()),
                    }
                };
                self.snapshots
                    .resize_completed(surface, generation, completion);
                continue;
            }
            // A capture can land while no cover is on screen: the worker of a
            // stand-in whose rebuild has not presented yet, or one whose
            // cover was dismissed between the resize answer and this frame.
            // The image is still the newest fact about that window, so it
            // replaces `last_screenshots` and the next present shows it; only
            // this frame has no rect to place it on (Item #170 P3).
            let presented = self.presented_rects.get(&logical).copied();
            match event {
                SnapshotWorkerEvent::ResizeRequest { .. } => unreachable!(),
                SnapshotWorkerEvent::Ready { screenshot, .. } => {
                    if !screenshot.has_visible_content() {
                        if self.blank_frame_reported.insert(logical) {
                            let message = if self.last_screenshots.contains_key(&logical) {
                                "stand-in capture returned blank frame; keeping last snapshot"
                            } else {
                                "stand-in capture returned blank frame; skipping initial write"
                            };
                            let mut fields = BTreeMap::new();
                            fields.insert("window".into(), surface.0.to_string());
                            fields
                                .insert("reason".into(), "blank or fully transparent frame".into());
                            self.diagnostics.report(DiagnosticEvent::new(
                                DiagnosticLevel::Notice,
                                message,
                                fields,
                                BTreeMap::new(),
                            ));
                        }
                        continue;
                    }
                    self.capture_failure_reported.remove(&logical);
                    self.blank_frame_reported.remove(&logical);
                    let had_cached = self
                        .last_screenshots
                        .insert(logical, screenshot.clone())
                        .is_some();
                    // A stand-in already showing a cached screenshot mid-flight
                    // skips the ~68ms Retina NSImage swap during its 250ms
                    // animation; the fresh frame stays cached in
                    // `last_screenshots` for the next present. First-ever
                    // captures (`!had_cached`) and resident proxies still
                    // install immediately.
                    let skip_mid_flight_swap =
                        had_cached && self.transition_resize_parking_suppressed.contains(&logical);
                    if !skip_mid_flight_swap && let Some(rect) = presented {
                        self.presenter.present(
                            logical,
                            rect,
                            StandInContent::Snapshot(Some(screenshot)),
                        );
                    }
                }
                SnapshotWorkerEvent::PermissionDenied { .. } => {
                    self.capture_failed(logical, surface, presented, "permissionDenied");
                }
                SnapshotWorkerEvent::Unavailable { .. } => {
                    self.capture_failed(logical, surface, presented, "unavailable");
                }
            }
        }
    }

    fn settle(&mut self, logical: LogicalWindowId, write: StandInWrite) -> StandInLanding {
        // Nothing is on screen to settle; treat it as already hidden so a
        // caller retrying a pending cover drops it from its retry list.
        let Some(rect) = self.presented_rects.get(&logical).copied() else {
            return StandInLanding::Hide;
        };
        let Some(surface) = self.surface_for(logical) else {
            self.forget_presentation(logical);
            self.presenter.settle(logical, StandInLanding::Hide);
            return StandInLanding::Hide;
        };
        let live = self.window_reading.live_window(surface).ok().flatten();
        let window_spaces = match self.display_reading.spaces_of_window(surface) {
            Ok(Some(spaces)) => Some(spaces),
            Ok(None) | Err(_) => None,
        };
        let displays = self.display_reading.displays().ok();
        let landing = stand_in_landing(&StandInLandingFacts {
            live: live.as_ref(),
            target: rect,
            window_spaces: window_spaces.as_deref(),
            displays: displays.as_deref(),
            write,
        });
        if landing == StandInLanding::Hide {
            self.forget_presentation(logical);
            let fade_out_ms = self.standin_fade_out_duration_ms;
            if fade_out_ms > 0 {
                self.presenter
                    .dismiss_with_fade(logical, u64::from(fade_out_ms));
            } else {
                self.presenter.dismiss(logical);
            }
        } else {
            self.presenter.settle(logical, landing);
        }
        landing
    }

    fn dismiss_all(&mut self) {
        let ids = self.presented_rects.keys().copied().collect::<Vec<_>>();
        for logical in ids {
            self.dismiss(logical);
        }
        self.snapshot_targets.clear();
        self.active_worker_targets.clear();
        self.visible_windows.clear();
        // `last_screenshots` survives a dismiss-all on purpose: pause and
        // Stage Manager keep the windows managed, so resuming a cover reuses
        // its last picture instead of showing blank glass (Item #170).
        self.transition_resize_parking_suppressed.clear();
        self.split_handle_follow_suppressed.clear();
        self.slot_drag_follow_suppressed.clear();
    }

    fn retire_all(&mut self) {
        // Shutdown already dismissed everything; this orders the resident
        // proxy windows out and forgets them so a restart never reuses a
        // window number from the previous daemon run.
        self.dismiss_all();
        self.last_screenshots.clear();
        self.capture_failure_reported.clear();
        self.blank_frame_reported.clear();
        self.modes.clear();
        self.presenter.retire_all();
    }

    fn retain_presented(&mut self, keep: &BTreeSet<LogicalWindowId>) {
        let managed = self
            .presented_rects
            .keys()
            .chain(self.snapshot_targets.keys())
            .copied()
            .collect::<BTreeSet<_>>();
        for logical in managed {
            if !keep.contains(&logical) {
                // No longer managed: drop the platform window and the picture
                // that belonged to it (Item #170).
                let was_presented = self.presented_rects.contains_key(&logical);
                let window = self
                    .surface_for(logical)
                    .map(|surface| surface.0.to_string())
                    .unwrap_or_else(|| logical.0.to_string());
                self.retire(logical);
                self.last_screenshots.remove(&logical);
                if was_presented {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window);
                    fields.insert("reason".into(), "window left management".into());
                    self.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Notice,
                        "stand-in retired; window left management",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
    }

    fn register_deferred_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        if self.surface_for(stand_in).is_none() {
            return;
        }
        if self.active_worker_targets.contains(&stand_in) {
            // An active worker still holds the previous generation for this
            // target; rewriting it here would make its events stale forever.
            return;
        }
        if self
            .snapshot_targets
            .get(&stand_in)
            .is_some_and(|(_, existing)| *existing == target)
        {
            return;
        }
        let generation = self.next_generation();
        self.snapshot_targets.insert(stand_in, (generation, target));
    }

    fn set_visible_windows(&mut self, visible: &BTreeSet<LogicalWindowId>) {
        self.visible_windows = visible.clone();
        let active = self
            .active_worker_targets
            .iter()
            .copied()
            .collect::<Vec<_>>();
        for logical in active {
            if !visible.contains(&logical) {
                self.active_worker_targets.remove(&logical);
                let next_gen = self.next_generation();
                if let Some((generation, _)) = self.snapshot_targets.get_mut(&logical) {
                    *generation = next_gen;
                }
                if let Some(surface) = self.surface_for(logical) {
                    self.snapshots.unregister(surface);
                }
            }
        }
        let to_resume = self
            .snapshot_targets
            .iter()
            .filter_map(|(logical, (_, target))| {
                (visible.contains(logical) && !self.active_worker_targets.contains(logical))
                    .then_some((*logical, *target))
            })
            .collect::<Vec<_>>();
        for (logical, target) in to_resume {
            let Some(surface) = self.surface_for(logical) else {
                continue;
            };
            let generation = self.next_generation();
            if let Some((stored_generation, _)) = self.snapshot_targets.get_mut(&logical) {
                *stored_generation = generation;
            }
            self.active_worker_targets.insert(logical);
            self.snapshots.register(surface, generation, target);
        }
    }

    fn stand_in_at(&self, point: spool_domain::Point) -> Option<LogicalWindowId> {
        self.presented_rects
            .iter()
            .find_map(|(logical, rect)| rect.contains(point).then_some(*logical))
    }

    fn stand_in_rect(&self, logical: LogicalWindowId) -> Option<Rect> {
        self.presented_rects.get(&logical).copied()
    }

    fn standin_window_number(&self, logical: LogicalWindowId) -> Option<WindowId> {
        self.presenter
            .stand_in_window_number(logical)
            .and_then(platform_window_number)
    }

    fn presented_windows(&self) -> Vec<LogicalWindowId> {
        self.presented_rects.keys().copied().collect()
    }

    fn bind_control_grace(&mut self, grace: ControlGrace) {
        self.control_grace = grace;
    }

    fn set_transition_resize_parking_suppressed(&mut self, windows: &BTreeSet<LogicalWindowId>) {
        self.transition_resize_parking_suppressed = windows.clone();
    }

    fn set_split_handle_follow_suppressed(&mut self, windows: &BTreeSet<LogicalWindowId>) {
        self.split_handle_follow_suppressed = windows.clone();
    }

    #[cfg(test)]
    fn split_handle_follow_suppressed(&self) -> BTreeSet<LogicalWindowId> {
        self.split_handle_follow_suppressed.clone()
    }

    fn set_slot_drag_follow_suppressed(&mut self, windows: &BTreeSet<LogicalWindowId>) {
        self.slot_drag_follow_suppressed = windows.clone();
    }

    #[cfg(test)]
    fn slot_drag_follow_suppressed(&self) -> BTreeSet<LogicalWindowId> {
        self.slot_drag_follow_suppressed.clone()
    }

    fn follow_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        // Only a cover that is already on screen follows: an unrecorded rect
        // would present a cover the drag never raised.
        if !self.presented_rects.contains_key(&stand_in) {
            return self.set_stand_in_frame(stand_in, rect);
        }
        let moved = self.presenter.set_stand_in_frame(stand_in, rect);
        if moved {
            self.presented_rects.insert(stand_in, rect);
        }
        moved
    }

    fn presented_standins(&self) -> Vec<(LogicalWindowId, WindowId)> {
        self.presented_rects
            .keys()
            .filter_map(|logical| {
                self.presenter
                    .stand_in_window_number(*logical)
                    .and_then(platform_window_number)
                    .map(|number| (*logical, number))
            })
            .collect()
    }

    fn standin_content(&self, logical: LogicalWindowId) -> Option<StandInContent> {
        self.presented_rects
            .contains_key(&logical)
            .then(|| StandInContent::Snapshot(self.last_screenshots.get(&logical).cloned()))
    }

    fn standin_snapshot_target(&self, logical: LogicalWindowId) -> Option<SnapshotTarget> {
        self.snapshot_targets
            .get(&logical)
            .map(|(_, target)| *target)
    }

    fn standin_window_frame(&self, logical: LogicalWindowId) -> Option<Rect> {
        self.presenter.stand_in_window_frame(logical)
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        self.presenter.proxy_inventory()
    }
}

impl ManagedStandIns {
    /// A failed capture never deletes the last valid snapshot and never sends
    /// a clear instruction: the stand-in keeps whatever picture it last
    /// installed, whether or not a cover is currently presented. The failure
    /// is recorded visibly once per episode even when the cover is off screen.
    fn capture_failed(
        &mut self,
        logical: LogicalWindowId,
        surface: WindowId,
        presented: Option<Rect>,
        reason: &str,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), surface.0.to_string());
        fields.insert("reason".into(), reason.into());
        if !self.capture_failure_reported.insert(logical) {
            return;
        }
        let message = if self.last_screenshots.contains_key(&logical) {
            "stand-in capture failed; keeping last snapshot"
        } else if presented.is_some() {
            "stand-in capture failed with no cached snapshot"
        } else {
            "stand-in capture failed with no presented stand-in"
        };
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
}
