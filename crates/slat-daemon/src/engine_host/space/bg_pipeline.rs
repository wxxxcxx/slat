//! Unified state machine & worker owner for background `UserDesktop` Space
//! discovery, AX fact hydration, and pre-layout settle retries.
//!
//! Owns all 7 previously public collections privately behind semantic verbs
//! and holds the non-optional [`BackgroundSpaceWorker`] seam (production:
//! `ThreadedBgSpaceWorker`; tests: `InlineBgSpaceWorker` or fake).

use super::bg_settle::BgLayoutSettleRetries;
use super::bg_worker::{
    BackgroundSpaceWorker, BgHydrateRequest, BgLayoutWriteRequest, BgSpaceEvent, NoopBgSpaceWorker,
};
use slat_platform_api::legacy::{OffSpaceWindowFacts, ProcessId, Rect, SpaceId, WindowId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

/// Maximum background windows processed in one engine tick.
pub(in crate::engine_host) const BG_DISCOVERY_BUDGET_PER_TICK: usize = 2;
/// Maximum pending items in the background discovery queue.
pub(in crate::engine_host) const BG_DISCOVERY_QUEUE_LIMIT: usize = 64;
const BG_DISCOVERY_BASE_COOLDOWN: Duration = Duration::from_secs(1);
const BG_DISCOVERY_MAX_COOLDOWN: Duration = Duration::from_secs(30);
/// Exhausted hydration items stay out of the enqueue path for this long so
/// one unreadable off-Space window cannot refill the worker forever.
const BG_DISCOVERY_EXHAUSTED_COOLDOWN: Duration = Duration::from_secs(60);
pub(super) const BG_DISCOVERY_MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EnqueueOutcome {
    Enqueued,
    Duplicate,
    Full,
}

#[derive(Debug, Clone)]
pub(in crate::engine_host) struct BgDiscoveryItem {
    pub(super) space: SpaceId,
    pub(super) window: WindowId,
    pub(super) pid: ProcessId,
    pub(super) screen_bounds: Rect,
    pub(super) attempts: u32,
    pub(super) not_before: Option<Instant>,
}

/// Single owner of background Space discovery queues, hydrated facts, in-flight
/// deduplication, settle retries, and the non-optional [`BackgroundSpaceWorker`].
pub(in crate::engine_host) struct BackgroundSpacePipeline {
    queue: VecDeque<BgDiscoveryItem>,
    bg_layout_dirty: BTreeSet<SpaceId>,
    bg_layout_settle: BgLayoutSettleRetries,
    rejected: BTreeSet<(SpaceId, WindowId)>,
    exhausted_until: BTreeMap<(SpaceId, WindowId), Instant>,
    hydrated_facts: BTreeMap<(SpaceId, WindowId), OffSpaceWindowFacts>,
    in_flight_hydrations: BTreeSet<(SpaceId, WindowId)>,
    in_flight_layouts: BTreeSet<SpaceId>,
    pending_bg_layouts: BTreeMap<SpaceId, usize>,
    worker: Box<dyn BackgroundSpaceWorker>,
}

impl Default for BackgroundSpacePipeline {
    fn default() -> Self {
        Self::new(Box::new(NoopBgSpaceWorker))
    }
}

impl BackgroundSpacePipeline {
    pub(in crate::engine_host) fn new(worker: Box<dyn BackgroundSpaceWorker>) -> Self {
        Self {
            queue: VecDeque::new(),
            bg_layout_dirty: BTreeSet::new(),
            bg_layout_settle: BgLayoutSettleRetries::default(),
            rejected: BTreeSet::new(),
            exhausted_until: BTreeMap::new(),
            hydrated_facts: BTreeMap::new(),
            in_flight_hydrations: BTreeSet::new(),
            in_flight_layouts: BTreeSet::new(),
            pending_bg_layouts: BTreeMap::new(),
            worker,
        }
    }

    pub(in crate::engine_host) fn set_worker(&mut self, worker: Box<dyn BackgroundSpaceWorker>) {
        self.worker = worker;
    }

    fn contains(&self, space: SpaceId, window: WindowId) -> bool {
        self.queue
            .iter()
            .any(|item| item.space == space && item.window == window)
    }

    pub(super) fn enqueue_if_ready(
        &mut self,
        space: SpaceId,
        window: WindowId,
        pid: ProcessId,
        screen_bounds: Rect,
        now: Instant,
    ) -> EnqueueOutcome {
        if self.exhausted_cooling(space, window, now) {
            return EnqueueOutcome::Duplicate;
        }
        if self.contains(space, window)
            || self.in_flight_hydrations.contains(&(space, window))
            || self.rejected.contains(&(space, window))
        {
            return EnqueueOutcome::Duplicate;
        }
        if self.queue.len() >= BG_DISCOVERY_QUEUE_LIMIT {
            return EnqueueOutcome::Full;
        }
        self.queue.push_back(BgDiscoveryItem {
            space,
            window,
            pid,
            screen_bounds,
            attempts: 0,
            not_before: None,
        });
        EnqueueOutcome::Enqueued
    }

    fn exhausted_cooling(&mut self, space: SpaceId, window: WindowId, now: Instant) -> bool {
        if let Some(&until) = self.exhausted_until.get(&(space, window)) {
            if now < until {
                return true;
            }
            self.exhausted_until.remove(&(space, window));
        }
        false
    }

    pub(in crate::engine_host) fn seed_hydrated_facts(
        &mut self,
        space: SpaceId,
        window: WindowId,
        facts: OffSpaceWindowFacts,
    ) {
        if self.hydrated_facts.len() >= BG_DISCOVERY_QUEUE_LIMIT {
            self.hydrated_facts.clear();
        }
        self.hydrated_facts.insert((space, window), facts);
    }

    pub(in crate::engine_host) fn hydrated_facts(
        &self,
        space: SpaceId,
        window: WindowId,
    ) -> Option<&OffSpaceWindowFacts> {
        self.hydrated_facts.get(&(space, window))
    }

    pub(super) fn hydrated_facts_for_space(
        &self,
        space: SpaceId,
    ) -> Vec<(WindowId, OffSpaceWindowFacts)> {
        self.hydrated_facts
            .iter()
            .filter(|((fact_space, _), _)| *fact_space == space)
            .map(|((_, surface), facts)| (*surface, facts.clone()))
            .collect()
    }

    pub(super) fn note_admitted(
        &mut self,
        space: SpaceId,
        window: WindowId,
        facts: Option<OffSpaceWindowFacts>,
    ) {
        self.exhausted_until.remove(&(space, window));
        if let Some(facts) = facts {
            self.seed_hydrated_facts(space, window, facts);
        }
        self.mark_dirty(space);
    }

    pub(super) fn reject(&mut self, space: SpaceId, window: WindowId) {
        self.exhausted_until.remove(&(space, window));
        if self.rejected.len() >= BG_DISCOVERY_QUEUE_LIMIT {
            self.rejected.clear();
        }
        self.rejected.insert((space, window));
    }

    pub(super) fn requeue_failed(&mut self, mut item: BgDiscoveryItem, now: Instant) {
        item.attempts = item.attempts.saturating_add(1);
        if item.attempts >= BG_DISCOVERY_MAX_ATTEMPTS {
            if self.exhausted_until.len() >= BG_DISCOVERY_QUEUE_LIMIT {
                self.exhausted_until.clear();
            }
            self.exhausted_until.insert(
                (item.space, item.window),
                now + BG_DISCOVERY_EXHAUSTED_COOLDOWN,
            );
            return;
        }
        item.not_before = Some(now + Self::cooldown(item.attempts));
        self.queue.push_back(item);
    }

    pub(super) fn mark_dirty(&mut self, space: SpaceId) {
        self.bg_layout_settle.clear(space);
        self.bg_layout_dirty.insert(space);
    }

    pub(super) fn reinsert_dirty(&mut self, space: SpaceId) {
        self.bg_layout_dirty.insert(space);
    }

    pub(super) fn has_queued_hydrations(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(super) fn has_dirty_spaces(&self) -> bool {
        !self.bg_layout_dirty.is_empty()
    }

    /// Whether a background hydration or pre-layout pass is ready at `now`.
    pub(in crate::engine_host) fn has_ready_work(&self, now: Instant) -> bool {
        self.queue
            .iter()
            .any(|item| item.not_before.is_none_or(|deadline| now >= deadline))
            || self
                .bg_layout_dirty
                .iter()
                .any(|space| !self.bg_layout_settle.is_cooling(*space, now))
    }

    /// The earliest cooldown or settle-retry deadline still pending.
    pub(in crate::engine_host) fn next_deadline(&self) -> Option<Instant> {
        let queued = self.queue.iter().filter_map(|item| item.not_before).min();
        let layout = self.bg_layout_settle.next_deadline(&self.bg_layout_dirty);
        queued.into_iter().chain(layout).min()
    }

    pub(super) fn take_next_dirty_space(&mut self, now: Instant) -> Option<SpaceId> {
        let space = self
            .bg_layout_dirty
            .iter()
            .copied()
            .find(|space| !self.bg_layout_settle.is_cooling(*space, now))?;
        self.bg_layout_dirty.remove(&space);
        Some(space)
    }

    pub(in crate::engine_host) fn is_layout_in_flight(&self, space: SpaceId) -> bool {
        self.in_flight_layouts.contains(&space)
    }

    fn next_ready_index(&self, now: Instant) -> Option<usize> {
        self.queue.iter().position(|item| {
            !self
                .in_flight_hydrations
                .contains(&(item.space, item.window))
                && item.not_before.is_none_or(|deadline| now >= deadline)
        })
    }

    /// Submit up to [`BG_DISCOVERY_BUDGET_PER_TICK`] ready hydration items to
    /// the worker. Returns `Some(window)` if the worker refused submission.
    pub(super) fn dispatch_hydrations(&mut self, now: Instant) -> Option<WindowId> {
        let mut budget = BG_DISCOVERY_BUDGET_PER_TICK;
        while budget > 0 {
            if self.in_flight_hydrations.len() >= BG_DISCOVERY_BUDGET_PER_TICK {
                break;
            }
            let Some(index) = self.next_ready_index(now) else {
                break;
            };
            let Some(item) = self.queue.remove(index) else {
                break;
            };
            budget -= 1;
            let key = (item.space, item.window);
            let request = BgHydrateRequest {
                space: item.space,
                window: item.window,
                pid: item.pid,
                screen_bounds: item.screen_bounds,
                attempts: item.attempts,
            };
            self.in_flight_hydrations.insert(key);
            if !self.worker.submit_hydrate(request) {
                self.in_flight_hydrations.remove(&key);
                self.queue.push_back(item);
                return Some(key.1);
            }
        }
        None
    }

    pub(super) fn submit_layout(
        &mut self,
        request: BgLayoutWriteRequest,
        candidate: usize,
    ) -> bool {
        let space = request.space;
        self.in_flight_layouts.insert(space);
        self.pending_bg_layouts.insert(space, candidate);
        if !self.worker.submit_layout_writes(request) {
            self.in_flight_layouts.remove(&space);
            self.pending_bg_layouts.remove(&space);
            self.bg_layout_dirty.insert(space);
            return false;
        }
        true
    }

    pub(super) fn drain_worker_events(&mut self) -> (Option<String>, Vec<BgSpaceEvent>) {
        (self.worker.take_startup_error(), self.worker.drain_events())
    }

    pub(super) fn finish_hydration_in_flight(&mut self, space: SpaceId, window: WindowId) {
        self.in_flight_hydrations.remove(&(space, window));
    }

    pub(super) fn finish_layout_in_flight(&mut self, space: SpaceId) -> Option<usize> {
        self.in_flight_layouts.remove(&space);
        self.pending_bg_layouts.remove(&space)
    }

    pub(super) fn schedule_settle_retry(&mut self, space: SpaceId, now: Instant) -> bool {
        let scheduled = self.bg_layout_settle.schedule(space, now);
        if scheduled {
            self.bg_layout_dirty.insert(space);
        }
        scheduled
    }

    pub(super) fn clear_settle_retry(&mut self, space: SpaceId) {
        self.bg_layout_settle.clear(space);
    }

    fn cooldown(attempts: u32) -> Duration {
        let shift = attempts.saturating_sub(1).min(4);
        BG_DISCOVERY_BASE_COOLDOWN
            .saturating_mul(1_u32 << shift)
            .min(BG_DISCOVERY_MAX_COOLDOWN)
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn is_dirty(&self, space: SpaceId) -> bool {
        self.bg_layout_dirty.contains(&space)
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn has_any_dirty(&self) -> bool {
        !self.bg_layout_dirty.is_empty()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn mark_dirty_for_test(&mut self, space: SpaceId) {
        self.bg_layout_dirty.insert(space);
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn queue_len(&self) -> usize {
        self.queue.len()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn queue_is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn has_in_flight_hydration(
        &self,
        space: SpaceId,
        window: WindowId,
    ) -> bool {
        self.in_flight_hydrations.contains(&(space, window))
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn in_flight_hydrations_is_empty(&self) -> bool {
        self.in_flight_hydrations.is_empty()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn in_flight_layouts_is_empty(&self) -> bool {
        self.in_flight_layouts.is_empty()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn settle_retries_used(&self, space: SpaceId) -> u8 {
        self.bg_layout_settle.retries_used(space)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_item_cools_down_before_it_is_ready_again() {
        let mut pipeline = BackgroundSpacePipeline::default();
        let now = Instant::now();
        assert_eq!(
            pipeline.enqueue_if_ready(
                SpaceId(8),
                WindowId(1),
                ProcessId(9),
                Rect::new(0.0, 0.0, 100.0, 100.0),
                now,
            ),
            EnqueueOutcome::Enqueued
        );
        assert_eq!(
            pipeline.enqueue_if_ready(
                SpaceId(8),
                WindowId(1),
                ProcessId(9),
                Rect::new(0.0, 0.0, 100.0, 100.0),
                now,
            ),
            EnqueueOutcome::Duplicate
        );
        let Some(failed) = pipeline.queue.pop_front() else {
            panic!("enqueued item must exist");
        };
        pipeline.requeue_failed(failed, now);
        assert!(pipeline.next_ready_index(now).is_none());
        assert!(
            pipeline
                .next_ready_index(now + BackgroundSpacePipeline::cooldown(1))
                .is_some()
        );
    }

    #[test]
    fn exhausted_item_is_cooled_down_then_allowed_after_60s() {
        let mut pipeline = BackgroundSpacePipeline::default();
        let now = Instant::now();
        let item = BgDiscoveryItem {
            space: SpaceId(8),
            window: WindowId(1),
            pid: ProcessId(9),
            screen_bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
            attempts: BG_DISCOVERY_MAX_ATTEMPTS - 1,
            not_before: None,
        };
        pipeline.requeue_failed(item, now);
        assert!(pipeline.exhausted_cooling(SpaceId(8), WindowId(1), now + Duration::from_secs(59)));
        assert!(!pipeline.exhausted_cooling(
            SpaceId(8),
            WindowId(1),
            now + BG_DISCOVERY_EXHAUSTED_COOLDOWN
        ));
        pipeline.note_admitted(SpaceId(8), WindowId(1), None);
        assert!(!pipeline.exhausted_cooling(SpaceId(8), WindowId(1), now));
    }

    #[test]
    fn queue_is_bounded() {
        let mut pipeline = BackgroundSpacePipeline::default();
        let now = Instant::now();
        for window in 0..(BG_DISCOVERY_QUEUE_LIMIT as u32 + 5) {
            pipeline.enqueue_if_ready(
                SpaceId(8),
                WindowId(window),
                ProcessId(9),
                Rect::new(0.0, 0.0, 100.0, 100.0),
                now,
            );
        }
        assert_eq!(pipeline.queue.len(), BG_DISCOVERY_QUEUE_LIMIT);
    }
}
