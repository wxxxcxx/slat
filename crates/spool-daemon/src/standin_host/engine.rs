use super::managed::ManagedStandIns;
use super::traits::EngineStandIns;
use crate::engine_host::ControlGrace;
use crate::identity_bridge::{legacy_logical_to_surface, legacy_surface_to_logical};
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use spool_domain::{
    DiagnosticEvent, ProxyInventory, Rect, SnapshotTarget, StandInContent, StandInLanding,
    StandInLandingFacts, StandInPresenter, StandInWrite, WindowId, WriteIntent, stand_in_landing,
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
        self.transition_resize_parking_suppressed.clear();
    }

    fn drain_events(&mut self) {
        for event in self.snapshots.drain_events() {
            let window_id = event.window_id();
            let generation = event.generation();
            let Some((tracked_generation, _)) = self.snapshot_targets.get(&window_id) else {
                continue;
            };
            if *tracked_generation != generation {
                continue;
            }
            if let SnapshotWorkerEvent::ResizeRequest { frame, .. } = event {
                if !self.visible_windows.contains(&window_id) {
                    // Item #170 H2: the request still gets an answer. The
                    // worker pins `resize_requested` until it hears back, so a
                    // silently dropped request stops every later capture and
                    // the stand-in keeps its stale or missing content until a
                    // rebuild replaces the worker.
                    self.snapshots.resize_completed(
                        window_id,
                        generation,
                        ResizeCompletion::Deferred,
                    );
                    continue;
                }
                if self
                    .transition_resize_parking_suppressed
                    .contains(&window_id)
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
                    fields.insert("window".into(), window_id.0.to_string());
                    fields.insert("reason".into(), reason.into());
                    self.diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Notice,
                        message,
                        fields,
                        BTreeMap::new(),
                    ));
                    self.snapshots.resize_completed(
                        window_id,
                        generation,
                        ResizeCompletion::Deferred,
                    );
                    continue;
                }
                let completion = if self.control_grace.contains(window_id) {
                    // A control action owns this window's frame until its
                    // grace period ends; parking it would undo a reveal. The
                    // request stays open: the worker keeps the old ratio and
                    // asks again on the next refresh.
                    ResizeCompletion::Deferred
                } else {
                    match self
                        .writer
                        .write(window_id, WriteIntent::park_interactive(frame))
                    {
                        Ok(()) => ResizeCompletion::Completed,
                        Err(error) => ResizeCompletion::Refused(error.to_string()),
                    }
                };
                self.snapshots
                    .resize_completed(window_id, generation, completion);
                continue;
            }
            // A capture can land while no cover is on screen: the worker of a
            // stand-in whose rebuild has not presented yet, or one whose
            // cover was dismissed between the resize answer and this frame.
            // The image is still the newest fact about that window, so it
            // replaces `last_screenshots` and the next present shows it; only
            // this frame has no rect to place it on (Item #170 P3).
            let presented = self.presented_rects.get(&window_id).copied();
            match event {
                SnapshotWorkerEvent::ResizeRequest { .. } => unreachable!(),
                SnapshotWorkerEvent::Ready { screenshot, .. } => {
                    self.last_screenshots.insert(window_id, screenshot.clone());
                    if let Some(rect) = presented {
                        self.presenter.present(
                            legacy_surface_to_logical(window_id),
                            rect,
                            StandInContent::Snapshot(Some(screenshot)),
                        );
                    }
                }
                SnapshotWorkerEvent::PermissionDenied { .. }
                | SnapshotWorkerEvent::Unavailable { .. } => {
                    // A denied or failed capture is "no new snapshot", not a
                    // separate render state: keep the previous frame if there
                    // is one and otherwise leave the backdrop plus badge.
                    if let Some(rect) = presented {
                        self.presenter.present(
                            legacy_surface_to_logical(window_id),
                            rect,
                            StandInContent::Snapshot(None),
                        );
                    }
                }
            }
        }
    }

    fn settle(&mut self, window_id: WindowId, write: StandInWrite) -> StandInLanding {
        // Nothing is on screen to settle; treat it as already hidden so a
        // caller retrying a pending cover drops it from its retry list.
        let Some(rect) = self.presented_rects.get(&window_id).copied() else {
            return StandInLanding::Hide;
        };
        let live = self.window_reading.live_window(window_id).ok().flatten();
        let window_spaces = match self.display_reading.spaces_of_window(window_id) {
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
            self.forget_presentation(legacy_surface_to_logical(window_id));
        }
        self.presenter
            .settle(legacy_surface_to_logical(window_id), landing);
        landing
    }

    fn dismiss_all(&mut self) {
        let ids = self.presented_rects.keys().copied().collect::<Vec<_>>();
        for window_id in ids {
            self.dismiss(legacy_surface_to_logical(window_id));
        }
        self.snapshot_targets.clear();
        self.active_worker_targets.clear();
        self.visible_windows.clear();
        // `last_screenshots` survives a dismiss-all on purpose: pause and
        // Stage Manager keep the windows managed, so resuming a cover reuses
        // its last picture instead of showing blank glass (Item #170).
        self.transition_resize_parking_suppressed.clear();
    }

    fn retire_all(&mut self) {
        // Shutdown already dismissed everything; this orders the resident
        // proxy windows out and forgets them so a restart never reuses a
        // window number from the previous daemon run.
        self.dismiss_all();
        self.last_screenshots.clear();
        self.presenter.retire_all();
    }

    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>) {
        let managed = self
            .presented_rects
            .keys()
            .chain(self.snapshot_targets.keys())
            .copied()
            .collect::<BTreeSet<_>>();
        for window_id in managed {
            if !keep.contains(&window_id) {
                // No longer managed: drop the platform window and the picture
                // that belonged to it (Item #170).
                self.retire(legacy_surface_to_logical(window_id));
                self.last_screenshots.remove(&window_id);
            }
        }
    }

    fn set_visible_windows(&mut self, visible: &BTreeSet<WindowId>) {
        self.visible_windows = visible.clone();
        let active = self
            .active_worker_targets
            .iter()
            .copied()
            .collect::<Vec<_>>();
        for window_id in active {
            if !visible.contains(&window_id) {
                self.active_worker_targets.remove(&window_id);
                let next_gen = self.next_generation();
                if let Some((generation, _)) = self.snapshot_targets.get_mut(&window_id) {
                    *generation = next_gen;
                }
                self.snapshots.unregister(window_id);
            }
        }
        let to_resume = self
            .snapshot_targets
            .iter()
            .filter_map(|(window_id, (_, target))| {
                (visible.contains(window_id) && !self.active_worker_targets.contains(window_id))
                    .then_some((*window_id, *target))
            })
            .collect::<Vec<_>>();
        for (window_id, target) in to_resume {
            let generation = self.next_generation();
            if let Some((stored_generation, _)) = self.snapshot_targets.get_mut(&window_id) {
                *stored_generation = generation;
            }
            self.active_worker_targets.insert(window_id);
            self.snapshots.register(window_id, generation, target);
        }
    }

    fn stand_in_at(&self, point: spool_domain::Point) -> Option<WindowId> {
        self.presented_rects
            .iter()
            .find_map(|(window_id, rect)| rect.contains(point).then_some(*window_id))
    }

    fn stand_in_rect(&self, window_id: WindowId) -> Option<Rect> {
        self.presented_rects.get(&window_id).copied()
    }

    fn standin_window_number(&self, window_id: WindowId) -> Option<WindowId> {
        self.presenter
            .stand_in_window_number(legacy_surface_to_logical(window_id))
            .map(legacy_logical_to_surface)
    }

    fn presented_windows(&self) -> Vec<WindowId> {
        self.presented_rects.keys().copied().collect()
    }

    fn bind_control_grace(&mut self, grace: ControlGrace) {
        self.control_grace = grace;
    }

    fn set_transition_resize_parking_suppressed(&mut self, windows: &BTreeSet<WindowId>) {
        self.transition_resize_parking_suppressed = windows.clone();
    }

    fn presented_standins(&self) -> Vec<(WindowId, WindowId)> {
        self.presented_rects
            .keys()
            .filter_map(|window_id| {
                self.presenter
                    .stand_in_window_number(legacy_surface_to_logical(*window_id))
                    .map(|number| (*window_id, legacy_logical_to_surface(number)))
            })
            .collect()
    }

    fn standin_content(&self, window_id: WindowId) -> Option<StandInContent> {
        self.presented_rects
            .contains_key(&window_id)
            .then(|| StandInContent::Snapshot(self.last_screenshots.get(&window_id).cloned()))
    }

    fn standin_snapshot_target(&self, window_id: WindowId) -> Option<SnapshotTarget> {
        self.snapshot_targets
            .get(&window_id)
            .map(|(_, target)| *target)
    }

    fn standin_window_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.presenter
            .stand_in_window_frame(legacy_surface_to_logical(window_id))
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        self.presenter.proxy_inventory()
    }
}
