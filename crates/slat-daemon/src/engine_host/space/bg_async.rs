//! Engine-loop integration for the background Space worker: event draining,
//! in-flight deduplication and async dispatch for hydration and pre-layout.

use super::bg_discovery::{BackgroundHydration, BgDiscoveryItem};
use super::bg_settle::origin_off;
use super::bg_worker::{BgHydrateRequest, BgLayoutWriteRequest, BgSpaceEvent};
use super::*;
use slat_platform_api::legacy::{
    LogicalWindowId, OffSpaceWindowFacts, ReadError, WindowWriteError,
};
use std::collections::BTreeMap;

/// Classification of a Space for background pre-layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) enum BackgroundSpaceLookup {
    /// A non-visible `UserDesktop` Space; carries its owner display bounds.
    Target(Rect),
    /// Visible, fullscreen, other, or otherwise not a background desktop.
    Skip,
    /// Not listed in any display's readable Space strip yet.
    Unknown,
}

pub(in crate::engine_host) fn classify_background_user_desktop_space(
    displays: &[DisplayInfo],
    space: SpaceId,
) -> BackgroundSpaceLookup {
    if displays
        .iter()
        .any(|display| display.current_space == Some(space))
    {
        return BackgroundSpaceLookup::Skip;
    }
    let mut bounds = None;
    for display in displays {
        let Some(spaces) = display.spaces.as_ref() else {
            continue;
        };
        for info in spaces {
            if info.id != space {
                continue;
            }
            if info.kind == slat_platform_api::legacy::SpaceType::UserDesktop {
                bounds = Some(display.visible_frame);
            } else {
                return BackgroundSpaceLookup::Skip;
            }
        }
    }
    match bounds {
        Some(bounds) => BackgroundSpaceLookup::Target(bounds),
        None => BackgroundSpaceLookup::Unknown,
    }
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Consume every result the background worker completed since last tick.
    pub(in crate::engine_host) fn drain_background_space_events(&mut self, now: Instant) {
        let (startup_error, events) = self.bg_pipeline.drain_worker_events();
        if let Some(error) = startup_error {
            self.report_error("background Space worker unavailable", error);
        }
        for event in events {
            match event {
                BgSpaceEvent::Hydrated { request, result } => {
                    self.bg_pipeline
                        .finish_hydration_in_flight(request.space, request.window);
                    self.handle_background_hydration_result(request, result, now);
                }
                BgSpaceEvent::LayoutApplied {
                    space,
                    place_targets,
                    write_results,
                    server_frames,
                } => {
                    let candidate = self.bg_pipeline.finish_layout_in_flight(space);
                    let displays = match self.desktop.displays() {
                        Ok(displays) => displays,
                        Err(_) => continue,
                    };
                    if !matches!(
                        classify_background_user_desktop_space(&displays, space),
                        BackgroundSpaceLookup::Target(_)
                    ) {
                        self.clear_background_desired_writes(
                            write_results
                                .iter()
                                .map(|(window, _)| *window)
                                .chain(place_targets.keys().copied()),
                        );
                        let mut fields = BTreeMap::new();
                        fields.insert("space".into(), space.0.to_string());
                        self.desktop_diagnostics.report(DiagnosticEvent::new(
                            slat_platform_api::legacy::DiagnosticLevel::Debug,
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

    /// Whether a background window is transiently unmanageable (hidden app,
    /// minimized, full-screen, retired, or already vanished) and must not be
    /// admitted into a background Space's tree.
    pub(super) fn is_background_window_unmanageable(&self, window: WindowId) -> bool {
        if self.identity.is_retired_surface(window) || self.is_vanished_surface(window) {
            return true;
        }
        if let Ok(Some(live)) = self.desktop.live_window(window) {
            return !live.is_layout_writable_ignoring_on_screen();
        }
        self.desktop
            .recent_window_snapshot(window)
            .is_some_and(|snapshot| snapshot.is_hidden || snapshot.is_minimized)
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
                self.bg_pipeline.requeue_failed(item, now);
                return;
            }
            Err(error) => {
                self.report_window_error(
                    "background window AX facts unreadable",
                    item.window,
                    error.to_string(),
                );
                self.bg_pipeline.requeue_failed(item, now);
                return;
            }
        };
        match self.apply_background_hydration(&item, facts) {
            BackgroundHydration::Admitted | BackgroundHydration::Skipped => {}
            BackgroundHydration::Rejected => {
                self.bg_pipeline.reject(item.space, item.window);
            }
            BackgroundHydration::Failed(message) => {
                self.report_window_error(
                    "background window AX facts unreadable",
                    item.window,
                    message,
                );
                self.bg_pipeline.requeue_failed(item, now);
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
            slat_platform_api::legacy::DiagnosticLevel::Notice,
            "background window off-Space AX element not found",
            fields,
            BTreeMap::new(),
        ));
    }

    /// Advance the background queue for one engine tick.
    pub(in crate::engine_host) fn drain_background_space_discovery(&mut self, now: Instant) {
        if !self.bg_pipeline.has_queued_hydrations()
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || self.foreground_owns_tick()
        {
            return;
        }
        if let Some(window) = self.bg_pipeline.dispatch_hydrations(now) {
            self.report_error(
                "background Space hydration worker unavailable",
                format!("window #{}", window.0),
            );
        }
        self.drain_background_space_events(now);
    }

    /// Plan one background Space on the engine thread, then hand its off-Space
    /// placements to the background worker.
    pub(super) fn run_background_space_layout_async(
        &mut self,
        space: SpaceId,
        screen_bounds: Rect,
        now: Instant,
    ) {
        let Some(layout) = self.compute_background_layout(space, screen_bounds, now) else {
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
        let engine_owned = self.engine_writes_geometry;
        let surfaces: Vec<WindowId> = layout
            .deferred_writes
            .iter()
            .map(|write| write.window)
            .chain(layout.place_targets.keys().copied())
            .collect();
        if engine_owned {
            // Background Space pre-layout writes join the Engine convergence
            // set (ledger, settlement confirmer and budget) instead of the
            // worker writing the platform directly.
            self.seed_background_desired_writes(&layout.deferred_writes);
            self.converge_desired_geometry_at(now);
        }
        let request = BgLayoutWriteRequest {
            space,
            writes: layout.deferred_writes,
            place_targets: layout.place_targets,
            engine_owned,
        };
        if !self
            .bg_pipeline
            .submit_layout(request, candidate.unwrap_or(0))
        {
            if engine_owned {
                self.clear_background_desired_writes(surfaces);
            }
            self.report_error(
                "background Space layout worker unavailable",
                format!("Space {}", space.0),
            );
        }
    }

    /// Seed the background Space's ordered planned writes into the shared
    /// desired buffer so the next Engine convergence issues them as OffSpace
    /// placements and records them through the ledger/confirmer.
    fn seed_background_desired_writes(&mut self, writes: &[super::bg_worker::BgPlannedWrite]) {
        let mut buffer = self
            .desired_writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for planned in writes {
            let captured = captured_window_write(&planned.intent, true);
            match buffer.get_mut(&planned.window) {
                Some(entry) => {
                    entry.frame = captured.frame;
                    entry.clamping = captured.clamping;
                    entry.override_memory = true;
                    entry.background = true;
                    entry.write = captured.write;
                    entry.write_legs.push(captured.leg());
                }
                None => {
                    buffer.insert(planned.window, captured);
                }
            }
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
        self.clear_background_desired_writes(
            write_results
                .iter()
                .map(|(window, _)| *window)
                .chain(place_targets.keys().copied()),
        );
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
                    slat_platform_api::legacy::DiagnosticLevel::Notice,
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
            let scheduled = self.bg_pipeline.schedule_settle_retry(space, now);
            if !scheduled {
                self.report_unsettled_background_layout(space, &settle_deviations);
            }
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            fields.insert("reason".into(), reasons.join(","));
            fields.insert("scheduled".into(), scheduled.to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Notice,
                "background Space pre-layout settle retry",
                fields,
                BTreeMap::new(),
            ));
        } else {
            self.bg_pipeline.clear_settle_retry(space);
        }
        if let Some(windows) = candidate.filter(|windows| *windows > 0)
            && !has_write_failure
            && !needs_settle_retry
        {
            self.report_background_layout_applied(space, windows);
        }
    }
}
