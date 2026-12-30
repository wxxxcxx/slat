//! Single owner of snapshot capture targets, worker generations, visibility
//! pause/resume, screenshot cache, and diagnostic deduplication inside
//! `StandInHost`.

use super::runtime::SnapshotRuntime;
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use slat_domain::{LogicalWindowId, SnapshotTarget, StandInContent, WindowId, WindowScreenshot};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct SnapshotCoordinator {
    runtime: Box<dyn SnapshotRuntime>,
    targets: BTreeMap<LogicalWindowId, (u64, SnapshotTarget)>,
    active_workers: BTreeSet<LogicalWindowId>,
    visible_windows: BTreeSet<LogicalWindowId>,
    last_screenshots: BTreeMap<LogicalWindowId, WindowScreenshot>,
    capture_failure_reported: BTreeSet<LogicalWindowId>,
    blank_frame_reported: BTreeSet<LogicalWindowId>,
    next_generation: u64,
}

impl SnapshotCoordinator {
    pub(super) fn new(runtime: Box<dyn SnapshotRuntime>) -> Self {
        Self {
            runtime,
            targets: BTreeMap::new(),
            active_workers: BTreeSet::new(),
            visible_windows: BTreeSet::new(),
            last_screenshots: BTreeMap::new(),
            capture_failure_reported: BTreeSet::new(),
            blank_frame_reported: BTreeSet::new(),
            next_generation: 0,
        }
    }

    pub(super) fn start(&mut self) {
        self.runtime.start();
    }

    pub(super) fn refresh_if_due(&mut self, now: std::time::Instant) {
        self.runtime.refresh_if_due(now);
    }

    pub(super) fn next_deadline(&self, now: std::time::Instant) -> Option<std::time::Instant> {
        self.runtime.next_deadline(now)
    }

    pub(super) fn stop(&mut self) {
        self.runtime.stop();
        self.targets.clear();
        self.active_workers.clear();
        self.visible_windows.clear();
        self.last_screenshots.clear();
        self.capture_failure_reported.clear();
        self.blank_frame_reported.clear();
    }

    pub(super) fn clear_active(&mut self) {
        self.targets.clear();
        self.active_workers.clear();
        self.visible_windows.clear();
    }

    pub(super) fn clear_cache_and_diagnostics(&mut self) {
        self.last_screenshots.clear();
        self.capture_failure_reported.clear();
        self.blank_frame_reported.clear();
    }

    pub(super) fn bump_generation(&mut self) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        self.next_generation
    }

    pub(super) fn mark_visible(&mut self, logical: LogicalWindowId) {
        self.visible_windows.insert(logical);
    }

    pub(super) fn is_visible(&self, logical: LogicalWindowId) -> bool {
        self.visible_windows.contains(&logical)
    }

    pub(super) fn register(
        &mut self,
        logical: LogicalWindowId,
        surface: WindowId,
        target: SnapshotTarget,
    ) {
        self.visible_windows.insert(logical);
        if self
            .targets
            .get(&logical)
            .is_some_and(|(_, existing)| *existing == target)
            && self.active_workers.contains(&logical)
        {
            return;
        }
        let generation = self.bump_generation();
        self.targets.insert(logical, (generation, target));
        self.active_workers.insert(logical);
        self.runtime.register(surface, generation, target);
    }

    pub(super) fn register_deferred(&mut self, logical: LogicalWindowId, target: SnapshotTarget) {
        if self.active_workers.contains(&logical) {
            return;
        }
        if self
            .targets
            .get(&logical)
            .is_some_and(|(_, existing)| *existing == target)
        {
            return;
        }
        let generation = self.bump_generation();
        self.targets.insert(logical, (generation, target));
    }

    pub(super) fn unregister(&mut self, logical: LogicalWindowId, surface: Option<WindowId>) {
        if self.targets.remove(&logical).is_some() {
            self.bump_generation();
            if self.active_workers.remove(&logical)
                && let Some(surface) = surface
            {
                self.runtime.unregister(surface);
            }
        }
    }

    pub(super) fn forget_presentation(
        &mut self,
        logical: LogicalWindowId,
        surface: Option<WindowId>,
    ) {
        self.unregister(logical, surface);
        self.visible_windows.remove(&logical);
        self.capture_failure_reported.remove(&logical);
        self.blank_frame_reported.remove(&logical);
    }

    pub(super) fn forget_screenshot(&mut self, logical: LogicalWindowId) {
        self.last_screenshots.remove(&logical);
    }

    pub(super) fn sync_visibility<F>(&mut self, visible: &BTreeSet<LogicalWindowId>, surface_for: F)
    where
        F: Fn(LogicalWindowId) -> Option<WindowId>,
    {
        self.visible_windows = visible.clone();
        let active = self.active_workers.iter().copied().collect::<Vec<_>>();
        for logical in active {
            if !visible.contains(&logical) {
                self.active_workers.remove(&logical);
                let next_gen = self.bump_generation();
                if let Some((generation, _)) = self.targets.get_mut(&logical) {
                    *generation = next_gen;
                }
                if let Some(surface) = surface_for(logical) {
                    self.runtime.unregister(surface);
                }
            }
        }
        let to_resume = self
            .targets
            .iter()
            .filter_map(|(logical, (_, target))| {
                (visible.contains(logical) && !self.active_workers.contains(logical))
                    .then_some((*logical, *target))
            })
            .collect::<Vec<_>>();
        for (logical, target) in to_resume {
            let Some(surface) = surface_for(logical) else {
                continue;
            };
            let generation = self.bump_generation();
            if let Some((stored_generation, _)) = self.targets.get_mut(&logical) {
                *stored_generation = generation;
            }
            self.active_workers.insert(logical);
            self.runtime.register(surface, generation, target);
        }
    }

    pub(super) fn drain_matching_events<F>(
        &mut self,
        logical_for: F,
    ) -> Vec<(LogicalWindowId, WindowId, u64, SnapshotWorkerEvent)>
    where
        F: Fn(WindowId) -> Option<LogicalWindowId>,
    {
        let mut matched = Vec::new();
        for event in self.runtime.drain_events() {
            let surface = event.window_id();
            let generation = event.generation();
            let Some(logical) = logical_for(surface) else {
                continue;
            };
            let Some((tracked_generation, _)) = self.targets.get(&logical) else {
                continue;
            };
            if *tracked_generation != generation {
                continue;
            }
            matched.push((logical, surface, generation, event));
        }
        matched
    }

    pub(super) fn resize_completed(
        &mut self,
        surface: WindowId,
        generation: u64,
        completion: ResizeCompletion,
    ) {
        self.runtime
            .resize_completed(surface, generation, completion);
    }

    pub(super) fn resolve_present_content(
        &mut self,
        logical: LogicalWindowId,
        already_presented: bool,
        content: StandInContent,
    ) -> StandInContent {
        match content {
            StandInContent::Snapshot(Some(screenshot)) => {
                self.last_screenshots.insert(logical, screenshot.clone());
                StandInContent::Snapshot(Some(screenshot))
            }
            StandInContent::Snapshot(None) if !already_presented => {
                StandInContent::Snapshot(self.last_screenshots.get(&logical).cloned())
            }
            other => other,
        }
    }

    pub(super) fn cache_screenshot(
        &mut self,
        logical: LogicalWindowId,
        screenshot: WindowScreenshot,
    ) -> bool {
        self.last_screenshots.insert(logical, screenshot).is_some()
    }

    pub(super) fn cached_screenshot(&self, logical: LogicalWindowId) -> Option<&WindowScreenshot> {
        self.last_screenshots.get(&logical)
    }

    pub(super) fn has_cached_screenshot(&self, logical: LogicalWindowId) -> bool {
        self.last_screenshots.contains_key(&logical)
    }

    pub(super) fn cached_screenshots(&self) -> &BTreeMap<LogicalWindowId, WindowScreenshot> {
        &self.last_screenshots
    }

    pub(super) fn target_for(&self, logical: LogicalWindowId) -> Option<SnapshotTarget> {
        self.targets.get(&logical).map(|(_, target)| *target)
    }

    pub(super) fn tracked_windows(&self) -> impl Iterator<Item = LogicalWindowId> + '_ {
        self.targets.keys().copied()
    }

    pub(super) fn note_blank_frame(&mut self, logical: LogicalWindowId) -> bool {
        self.blank_frame_reported.insert(logical)
    }

    pub(super) fn note_capture_failure(&mut self, logical: LogicalWindowId) -> bool {
        self.capture_failure_reported.insert(logical)
    }

    pub(super) fn clear_diagnostics_for(&mut self, logical: LogicalWindowId) {
        self.capture_failure_reported.remove(&logical);
        self.blank_frame_reported.remove(&logical);
    }

    #[cfg(test)]
    pub(super) fn replace_runtime(&mut self, runtime: Box<dyn SnapshotRuntime>) {
        self.runtime = runtime;
    }

    #[cfg(test)]
    pub(super) fn deferred_targets(&self) -> Vec<(LogicalWindowId, SnapshotTarget)> {
        self.targets
            .iter()
            .filter(|(logical, _)| !self.active_workers.contains(logical))
            .map(|(&logical, &(_, target))| (logical, target))
            .collect()
    }

    #[cfg(test)]
    pub(super) fn visible_windows(&self) -> &BTreeSet<LogicalWindowId> {
        &self.visible_windows
    }

    #[cfg(test)]
    pub(super) fn forget_visible_for_test(&mut self, logical: LogicalWindowId) {
        self.visible_windows.remove(&logical);
    }

    #[cfg(test)]
    pub(super) fn generation_for(&self, logical: LogicalWindowId) -> Option<u64> {
        self.targets
            .get(&logical)
            .map(|(generation, _)| *generation)
    }
}
