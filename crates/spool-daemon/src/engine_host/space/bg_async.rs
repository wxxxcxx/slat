//! Engine-loop integration for the background Space worker: event draining,
//! in-flight deduplication and async dispatch for hydration and pre-layout.

use super::bg_discovery::{
    BG_DISCOVERY_BUDGET_PER_TICK, BG_DISCOVERY_MAX_ATTEMPTS, BackgroundHydration,
    BackgroundSpaceDiscovery, BackgroundSpaceLookup, BgDiscoveryItem,
    classify_background_user_desktop_space,
};
use super::bg_settle::origin_off;
use super::bg_worker::{BgHydrateRequest, BgLayoutWriteRequest, BgSpaceEvent};
use super::*;
use spool_domain::{LogicalWindowId, OffSpaceWindowFacts, ReadError, WindowWriteError};
use std::collections::BTreeMap;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Consume every result the background worker completed since last tick.
    pub(in crate::engine_host) fn drain_background_space_events(&mut self, now: Instant) {
        let (startup_error, events) = match self.bg_worker.as_mut() {
            Some(worker) => (worker.take_startup_error(), worker.drain_events()),
            None => return,
        };
        if let Some(error) = startup_error {
            self.report_error("background Space worker unavailable", error);
        }
        for event in events {
            match event {
                BgSpaceEvent::Hydrated { request, result } => {
                    self.background_space_discovery
                        .in_flight_hydrations
                        .remove(&(request.space, request.window));
                    self.handle_background_hydration_result(request, result, now);
                }
                BgSpaceEvent::LayoutApplied {
                    space,
                    place_targets,
                    write_results,
                    server_frames,
                } => {
                    self.background_space_discovery
                        .in_flight_layouts
                        .remove(&space);
                    let candidate = self
                        .background_space_discovery
                        .pending_bg_layouts
                        .remove(&space);
                    let displays = match self.desktop.displays() {
                        Ok(displays) => displays,
                        Err(_) => continue,
                    };
                    if !matches!(
                        classify_background_user_desktop_space(&displays, space),
                        BackgroundSpaceLookup::Target(_)
                    ) {
                        let mut fields = BTreeMap::new();
                        fields.insert("space".into(), space.0.to_string());
                        self.desktop_diagnostics.report(DiagnosticEvent::new(
                            spool_domain::DiagnosticLevel::Debug,
                            "background Space pre-layout result arrived after Space left background",
                            fields,
                            BTreeMap::new(),
                        ));
                        continue;
                    }
                    self.finalize_background_layout_result(
                        space,
                        place_targets,
                        write_results,
                        server_frames,
                        candidate,
                        now,
                    );
                }
            }
        }
    }

    fn handle_background_hydration_result(
        &mut self,
        request: BgHydrateRequest,
        result: Result<Option<OffSpaceWindowFacts>, ReadError>,
        now: Instant,
    ) {
        let item = BgDiscoveryItem {
            space: request.space,
            window: request.window,
            pid: request.pid,
            screen_bounds: request.screen_bounds,
            attempts: request.attempts,
            not_before: None,
        };
        let facts = match result {
            Ok(Some(facts)) => facts,
            Ok(None) => {
                self.report_background_not_found(&item, "off-Space element missing");
                self.requeue_failed_background_item(item, now);
                return;
            }
            Err(error) => {
                self.report_window_error(
                    "background window AX facts unreadable",
                    item.window,
                    error.to_string(),
                );
                self.requeue_failed_background_item(item, now);
                return;
            }
        };
        match self.apply_background_hydration(&item, facts) {
            BackgroundHydration::Admitted => {}
            BackgroundHydration::Rejected => {
                self.background_space_discovery
                    .reject(item.space, item.window);
            }
            BackgroundHydration::Failed(message) => {
                self.report_window_error(
                    "background window AX facts unreadable",
                    item.window,
                    message,
                );
                self.requeue_failed_background_item(item, now);
            }
        }
    }

    fn report_background_not_found(&mut self, item: &BgDiscoveryItem, message: &str) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), item.window.0.to_string());
        fields.insert("space".into(), item.space.0.to_string());
        fields.insert("reason".into(), message.to_string());
        fields.insert("attempt".into(), (item.attempts + 1).to_string());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "background window off-Space AX element not found",
            fields,
            BTreeMap::new(),
        ));
    }

    /// Advance the background queue for one engine tick.
    pub(in crate::engine_host) fn drain_background_space_discovery(&mut self, now: Instant) {
        if self.background_space_discovery.queue.is_empty()
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || self.foreground_owns_tick()
        {
            return;
        }
        if self.bg_worker.is_some() {
            self.dispatch_background_hydrations(now);
            return;
        }
        let mut budget = BG_DISCOVERY_BUDGET_PER_TICK;
        while budget > 0 {
            let Some(index) = self.background_space_discovery.next_ready_index(now) else {
                break;
            };
            let Some(item) = self.background_space_discovery.queue.remove(index) else {
                break;
            };
            budget -= 1;
            let result = self.desktop.off_space_window_facts(item.pid, item.window);
            let request = BgHydrateRequest {
                space: item.space,
                window: item.window,
                pid: item.pid,
                screen_bounds: item.screen_bounds,
                attempts: item.attempts,
            };
            self.handle_background_hydration_result(request, result, now);
        }
    }

    fn dispatch_background_hydrations(&mut self, now: Instant) {
        let mut budget = BG_DISCOVERY_BUDGET_PER_TICK;
        while budget > 0 {
            if self.background_space_discovery.in_flight_hydrations.len()
                >= BG_DISCOVERY_BUDGET_PER_TICK
            {
                break;
            }
            let Some(index) = self.background_space_discovery.next_ready_index(now) else {
                break;
            };
            let Some(item) = self.background_space_discovery.queue.remove(index) else {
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
            self.background_space_discovery
                .in_flight_hydrations
                .insert(key);
            let submitted = self
                .bg_worker
                .as_mut()
                .is_some_and(|worker| worker.submit_hydrate(request));
            if !submitted {
                self.background_space_discovery
                    .in_flight_hydrations
                    .remove(&key);
                self.background_space_discovery.queue.push_back(item);
                self.report_error(
                    "background Space hydration worker unavailable",
                    format!("window #{}", key.1.0),
                );
                break;
            }
        }
    }

    /// Back off a failed item with exponential cooldown, dropping it after a
    /// bounded number of attempts so one unreadable window cannot stall the
    /// whole background queue or spin forever.
    fn requeue_failed_background_item(&mut self, item: BgDiscoveryItem, now: Instant) {
        let mut retry = item;
        retry.attempts = retry.attempts.saturating_add(1);
        if retry.attempts >= BG_DISCOVERY_MAX_ATTEMPTS {
            self.background_space_discovery
                .note_exhausted(retry.space, retry.window, now);
            return;
        }
        retry.not_before = Some(now + BackgroundSpaceDiscovery::cooldown(retry.attempts));
        self.background_space_discovery.queue.push_back(retry);
    }

    /// Plan one background Space on the engine thread, then hand its off-Space
    /// placements to the background worker.
    pub(super) fn run_background_space_layout_async(
        &mut self,
        space: SpaceId,
        screen_bounds: Rect,
        now: Instant,
    ) {
        let Some(layout) = self.compute_background_layout(space, screen_bounds, now, true) else {
            return;
        };
        self.report_background_layout_animation(space, layout.begins);
        let base_applied = layout.begins == 0
            && layout.report.unreadable_windows.is_empty()
            && layout.report.errors == 0
            && layout.contents_len > 0
            && layout.gate.borrow().values().all(|presented| *presented)
            && layout
                .report
                .window_results
                .iter()
                .all(|result| !matches!(result.status, LayoutWindowStatus::Rejected { .. }));
        let candidate = base_applied.then_some(layout.contents_len);
        if !(layout.report.unreadable_windows.is_empty() && layout.report.window_results.is_empty())
        {
            self.queue_failed_background_standins(space, &layout.gate, &layout.contents);
        }
        if layout.deferred_writes.is_empty() {
            self.finalize_background_layout_result(
                space,
                layout.place_targets,
                Vec::new(),
                BTreeMap::new(),
                candidate,
                now,
            );
            return;
        }
        self.background_space_discovery
            .in_flight_layouts
            .insert(space);
        self.background_space_discovery
            .pending_bg_layouts
            .insert(space, candidate.unwrap_or(0));
        let request = BgLayoutWriteRequest {
            space,
            writes: layout.deferred_writes,
            place_targets: layout.place_targets,
        };
        let submitted = self
            .bg_worker
            .as_mut()
            .is_some_and(|worker| worker.submit_layout_writes(request));
        if !submitted {
            self.background_space_discovery
                .in_flight_layouts
                .remove(&space);
            self.background_space_discovery
                .pending_bg_layouts
                .remove(&space);
            self.background_space_discovery
                .bg_layout_dirty
                .insert(space);
            self.report_error(
                "background Space layout worker unavailable",
                format!("Space {}", space.0),
            );
        }
    }

    fn finalize_background_layout_result(
        &mut self,
        space: SpaceId,
        place_targets: BTreeMap<WindowId, Rect>,
        write_results: Vec<(WindowId, Result<(), WindowWriteError>)>,
        server_frames: BTreeMap<WindowId, Option<Rect>>,
        candidate: Option<usize>,
        now: Instant,
    ) {
        let mut write_ok = BTreeMap::new();
        let mut has_write_failure = false;
        for (window, result) in &write_results {
            if let Err(error) = result {
                has_write_failure = true;
                write_ok.insert(*window, false);
                let mut fields = BTreeMap::new();
                fields.insert("space".into(), space.0.to_string());
                fields.insert("window".into(), window.0.to_string());
                fields.insert("error".into(), error.to_string());
                self.desktop_diagnostics.report(DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Notice,
                    "background Space pre-layout write failed",
                    fields,
                    BTreeMap::new(),
                ));
            } else {
                write_ok.insert(*window, true);
            }
        }
        let mut settle_deviations = Vec::new();
        let mut frame_missing = false;
        for (surface, target) in &place_targets {
            if write_ok.get(surface) != Some(&true) {
                continue;
            }
            let observed = match server_frames.get(surface) {
                Some(Some(observed)) => *observed,
                _ => {
                    frame_missing = true;
                    continue;
                }
            };
            if origin_off(*target, observed) {
                let logical = self
                    .identity
                    .logical_id_for_surface(*surface)
                    .unwrap_or_else(|| LogicalWindowId(u64::from(surface.0)));
                settle_deviations.push((logical, *target, observed));
            }
        }
        let origin_not_settled = !settle_deviations.is_empty();
        let needs_settle_retry = has_write_failure || frame_missing || origin_not_settled;
        if needs_settle_retry {
            let mut reasons = Vec::new();
            if has_write_failure {
                reasons.push("writeFailed");
            }
            if frame_missing {
                reasons.push("frameMissing");
            }
            if origin_not_settled {
                reasons.push("originDidNotSettle");
            }
            let scheduled = self
                .background_space_discovery
                .bg_layout_settle
                .schedule(space, now);
            if scheduled {
                self.background_space_discovery
                    .bg_layout_dirty
                    .insert(space);
            } else {
                self.report_unsettled_background_layout(space, &settle_deviations);
            }
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            fields.insert("reason".into(), reasons.join(","));
            fields.insert("scheduled".into(), scheduled.to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "background Space pre-layout settle retry",
                fields,
                BTreeMap::new(),
            ));
        } else {
            self.background_space_discovery
                .bg_layout_settle
                .clear(space);
        }
        if let Some(windows) = candidate.filter(|windows| *windows > 0)
            && !has_write_failure
            && !needs_settle_retry
        {
            self.report_background_layout_applied(space, windows);
        }
    }
}
