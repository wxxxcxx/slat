//! Instant, zero-animation pre-layout for background `UserDesktop` Spaces
//! (Item 213 ticket 03).
//!
//! One dirty background Space is laid out per tick after background AX
//! hydration, always yielding to any foreground transition or drag. The pass
//! addresses the named Space directly, never touches `current_space()` or
//! focus, writes through the off-Space instant path and never raises or
//! activates a window.

use super::bg_discovery::{BackgroundSpaceDiscovery, BackgroundSpaceLookup};
use super::bg_reader::BackgroundReader;
use super::bg_settle::{format_rect, origin_off};
use super::bg_writer::{BackgroundWindowWriter, DeferredBgWindowWriter};
use super::*;
use crate::engine_host::registry_ports::RegistryReader;
use crate::standin_host::EngineStandIns;
use spool_domain::{
    InstantPresentation, LayoutWindowStatus, LogicalWindowId, OffSpaceWindowFacts, PassFacts,
    PassOrigin, SnapshotTarget, SpaceId, StandIn, StandInContent, StandInMode, StandInPresenter,
    WindowId, WindowWriting, apply_settled_layout_with_transitions,
};
use std::cell::RefCell;
use std::rc::Rc;

impl BackgroundSpaceDiscovery {
    /// Seed AX facts for a window already admitted into a background Space so
    /// the instant pass does not depend on a later discovery read.
    pub(in crate::engine_host) fn seed_hydrated_facts(
        &mut self,
        space: SpaceId,
        window: WindowId,
        facts: OffSpaceWindowFacts,
    ) {
        if self.hydrated_facts.len() >= super::bg_discovery::BG_DISCOVERY_QUEUE_LIMIT {
            self.hydrated_facts.clear();
        }
        self.hydrated_facts.insert((space, window), facts);
    }
}

/// Shared success/failure gate between the stand-in layer and the park writer.
pub(super) type BackgroundPresentationGate = Rc<RefCell<BTreeMap<WindowId, bool>>>;

fn legacy_key(logical: LogicalWindowId) -> WindowId {
    WindowId(u32::try_from(logical.0).unwrap_or(u32::MAX))
}

pub(super) struct ComputedBackgroundLayout {
    pub(super) report: LayoutPassReport,
    pub(super) begins: usize,
    pub(super) contents_len: usize,
    pub(super) gate: BackgroundPresentationGate,
    pub(super) contents: BTreeMap<LogicalWindowId, StandInContent>,
    pub(super) place_targets: BTreeMap<WindowId, Rect>,
    pub(super) deferred_writes: Vec<super::bg_worker::BgPlannedWrite>,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    #[cfg(test)]
    pub(in crate::engine_host) fn drain_background_space_layout(&mut self) {
        self.drain_background_space_layout_at(Instant::now());
    }

    pub(in crate::engine_host) fn drain_background_space_layout_at(&mut self, now: Instant) {
        if self.background_space_discovery.bg_layout_dirty.is_empty()
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || self.foreground_owns_tick()
        {
            return;
        }
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(_) => return,
        };
        let mut deferred = Vec::new();
        let mut target = None;
        while let Some(space) = self.background_space_discovery.take_next_dirty_space(now) {
            if self
                .background_space_discovery
                .in_flight_layouts
                .contains(&space)
            {
                deferred.push(space);
                continue;
            }
            match crate::engine_host::space::bg_discovery::classify_background_user_desktop_space(
                &displays, space,
            ) {
                BackgroundSpaceLookup::Target(screen_bounds) => {
                    target = Some((space, screen_bounds));
                    break;
                }
                BackgroundSpaceLookup::Skip => {
                    // Strictly skip fullscreen, other and visible Spaces.
                }
                BackgroundSpaceLookup::Unknown => {
                    // The Space strip is not readable yet: keep the mark and
                    // surface the deferral instead of silently dropping work.
                    deferred.push(space);
                    let mut fields = BTreeMap::new();
                    fields.insert("space".into(), space.0.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Notice,
                        "background Space pre-layout deferred: Space inventory unreadable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
        for space in deferred {
            self.background_space_discovery
                .bg_layout_dirty
                .insert(space);
        }
        if let Some((space, screen_bounds)) = target {
            if self.bg_worker.is_some() {
                self.run_background_space_layout_async(space, screen_bounds, now);
            } else {
                self.run_background_space_layout(space, screen_bounds, now);
            }
        }
    }

    fn run_background_space_layout(&mut self, space: SpaceId, screen_bounds: Rect, now: Instant) {
        let Some(layout) = self.compute_background_layout(space, screen_bounds, now, false) else {
            return;
        };
        self.report_background_layout_animation(space, layout.begins);
        let mut settle_deviations = Vec::new();
        let mut unverified = false;
        for result in &layout.report.window_results {
            if !matches!(result.status, LayoutWindowStatus::Written(_)) {
                continue;
            }
            let Some(surface) = self.active_surface(result.window_id) else {
                continue;
            };
            let Some(target) = layout.place_targets.get(&surface).copied() else {
                continue;
            };
            let Some(observed) = self.desktop.window_server_frame(surface) else {
                unverified = true;
                continue;
            };
            if origin_off(target, observed) {
                settle_deviations.push((result.window_id, target, observed));
            }
        }
        let needs_settle_retry = !settle_deviations.is_empty();
        if needs_settle_retry {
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
        } else {
            self.background_space_discovery
                .bg_layout_settle
                .clear(space);
        }
        let applied = layout.begins == 0
            && layout.report.unreadable_windows.is_empty()
            && layout.report.errors == 0
            && layout.contents_len > 0
            && layout.gate.borrow().values().all(|presented| *presented)
            && layout
                .report
                .window_results
                .iter()
                .all(|result| !matches!(result.status, LayoutWindowStatus::Rejected { .. }))
            && !needs_settle_retry
            && !unverified;
        if applied {
            self.report_background_layout_applied(space, layout.contents_len);
        }
        if layout.report.unreadable_windows.is_empty() && layout.report.window_results.is_empty() {
            return;
        }
        self.queue_failed_background_standins(space, &layout.gate, &layout.contents);
    }

    pub(super) fn compute_background_layout(
        &mut self,
        space: SpaceId,
        screen_bounds: Rect,
        now: Instant,
        defer_writes: bool,
    ) -> Option<ComputedBackgroundLayout> {
        let config = self.spaces.config().clone();
        let facts = self.collect_background_facts(space);
        let grace = self.control_grace();
        let registry_reader = RegistryReader::new(&self.desktop, &self.identity);
        let reader = BackgroundReader::new(registry_reader, facts, !defer_writes);
        let gate: BackgroundPresentationGate = Rc::new(RefCell::new(BTreeMap::new()));
        let place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>> =
            Rc::new(RefCell::new(BTreeMap::new()));
        let planned_writes = Rc::new(RefCell::new(Vec::new()));
        // `DeferredBgWindowWriter` sits inside `RegistryWriter` (via
        // `control_grace_writer`) so every captured write and `place_targets`
        // entry carries the real platform surface `CGWindowID`, never the
        // domain's sequential `LogicalWindowId`, and control-grace filtering
        // still applies before deferral.
        let deferred = DeferredBgWindowWriter::new(
            &self.writer,
            defer_writes,
            place_targets.clone(),
            planned_writes.clone(),
        );
        let inner_writer = control_grace_writer(&deferred, &self.identity, grace);
        let writer = BackgroundWindowWriter {
            inner: inner_writer,
            gate: gate.clone(),
        };
        let pass_facts = PassFacts {
            origin: PassOrigin::Background,
            space_visibility: spool_domain::SpaceVisibility::Hidden,
            screen_bounds,
            offscreen_corner: config.offscreen_corner,
            standin_fade_out_duration_ms: config.standin_fade_out_duration_ms,
        };
        let (tree, memory) = self
            .spaces
            .layout_pass_state(Some(space), FocusOwner::None)?;
        let already_presented = self.standins.presented_windows();
        let mut contents = BTreeMap::new();
        for (_, window_id) in tree.all_leaves() {
            let content = self
                .standins
                .standin_content(window_id)
                .unwrap_or(StandInContent::Snapshot(None));
            // The stand-in query has no Space identity; the target Space's
            // SnapshotProxy memory confirms this cover belongs to the window
            // the unpark arm is about to park.
            if already_presented.contains(&window_id) && memory.has_standin_proxy(window_id) {
                gate.borrow_mut().insert(legacy_key(window_id), true);
            }
            contents.insert(window_id, content);
        }
        let mut standins = BackgroundStandIns {
            inner: &mut *self.standins,
            target_space: space,
            presented: gate.clone(),
            contents,
        };
        let mut presentation = InstantPresentation;
        let (report, begins) = apply_settled_layout_with_transitions(
            &tree,
            pass_facts,
            &reader,
            &writer,
            &self.desktop_diagnostics,
            &mut standins,
            memory,
            &mut presentation,
            now,
        );
        let contents = standins.contents;
        let place_targets = place_targets.borrow().clone();
        let deferred_writes = planned_writes.borrow().clone();
        Some(ComputedBackgroundLayout {
            report,
            begins: begins.len(),
            contents_len: contents.len(),
            gate,
            contents,
            place_targets,
            deferred_writes,
        })
    }

    pub(super) fn report_background_layout_animation(&mut self, space: SpaceId, begins: usize) {
        if begins > 0 {
            self.report_error(
                "background Space layout began an animation",
                format!("Space {} began {} transitions", space.0, begins),
            );
        }
    }

    pub(super) fn report_background_layout_applied(&mut self, space: SpaceId, windows: usize) {
        let mut fields = BTreeMap::new();
        fields.insert("space".into(), space.0.to_string());
        fields.insert("windows".into(), windows.to_string());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "background Space pre-layout applied",
            fields,
            BTreeMap::new(),
        ));
    }

    pub(super) fn report_unsettled_background_layout(
        &mut self,
        space: SpaceId,
        settle_deviations: &[(LogicalWindowId, Rect, Rect)],
    ) {
        for (logical, target, observed) in settle_deviations {
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            fields.insert("window".into(), logical.0.to_string());
            fields.insert("requested".into(), format_rect(*target));
            fields.insert("observed".into(), format_rect(*observed));
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "background Space pre-layout origin did not settle after bounded retries",
                fields,
                BTreeMap::new(),
            ));
        }
    }

    pub(super) fn queue_failed_background_standins(
        &mut self,
        space: SpaceId,
        gate: &BackgroundPresentationGate,
        contents: &BTreeMap<LogicalWindowId, StandInContent>,
    ) {
        let failed = gate
            .borrow()
            .iter()
            .filter_map(|(window_id, presented)| {
                (!presented).then_some(LogicalWindowId(u64::from(window_id.0)))
            })
            .collect::<Vec<_>>();
        for window_id in failed {
            let content = contents
                .get(&window_id)
                .cloned()
                .unwrap_or(StandInContent::Snapshot(None));
            self.queue_background_standin_rebuild(window_id, space, content);
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), self.window_label(window_id).to_string());
            fields.insert("space".into(), space.0.to_string());
            self.report_standin_space(
                spool_domain::DiagnosticLevel::Notice,
                "background stand-in could not be presented on target Space; real window left in place",
                fields,
            );
        }
    }

    fn collect_background_facts(
        &self,
        space: SpaceId,
    ) -> BTreeMap<LogicalWindowId, OffSpaceWindowFacts> {
        let mut facts = BTreeMap::new();
        for ((fact_space, surface), value) in &self.background_space_discovery.hydrated_facts {
            if *fact_space != space {
                continue;
            }
            if let Some(logical) = self.identity.logical_id_for_surface(*surface) {
                facts.insert(logical, value.clone());
            }
        }
        facts
    }
}

/// Stand-in layer redirecting proxy presentation to the background Space via
/// Ticket 01's zero-flash `present_on_space`, recording whether it succeeded.
struct BackgroundStandIns<'a> {
    inner: &'a mut dyn EngineStandIns,
    target_space: SpaceId,
    presented: BackgroundPresentationGate,
    contents: BTreeMap<LogicalWindowId, StandInContent>,
}

impl StandInPresenter for BackgroundStandIns<'_> {
    fn present(&mut self, stand_in: StandIn, rect: Rect, _content: StandInContent) {
        let content = self
            .contents
            .get(&stand_in)
            .cloned()
            .unwrap_or(StandInContent::Snapshot(None));
        let presented = EngineStandIns::present_on_space(
            self.inner,
            stand_in,
            self.target_space,
            rect,
            StandInMode::Resident,
            content,
        );
        self.presented
            .borrow_mut()
            .insert(legacy_key(stand_in), presented);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        if self.presented.borrow().get(&legacy_key(stand_in)) == Some(&true) {
            self.inner.register_deferred_snapshot(stand_in, target);
        }
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        self.inner.unregister_snapshot(stand_in);
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        if self.presented.borrow().get(&legacy_key(stand_in)) == Some(&true) {
            self.inner.set_mode(stand_in, mode);
        }
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.inner.dismiss(stand_in);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        self.inner.dismiss_with_fade(stand_in, duration_ms);
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: SpaceId) -> bool {
        self.inner.move_to_space(stand_in, target_space)
    }
}
