//! Instant, zero-animation pre-layout for background `UserDesktop` Spaces
//! (Item 213 ticket 03).
//!
//! One dirty background Space is laid out per tick after background AX
//! hydration, always yielding to any foreground transition or drag. The pass
//! addresses the named Space directly, never touches `current_space()` or
//! focus, plans the off-Space instant writes and never raises or activates a
//! window. The live path hands those plans to Engine convergence, which owns
//! the platform write, ledger, confirmer and budget; only the deterministic
//! legacy test seam executes them inline through the injected worker.

use super::bg_discovery::BackgroundSpaceLookup;
use super::bg_reader::BackgroundReader;
use super::bg_settle::format_rect;
use super::bg_writer::{BackgroundWindowWriter, DeferredBgWindowWriter};
use super::*;
use crate::engine_host::registry_ports::RegistryReader;
use crate::standin_host::BackgroundPresentationGate;
use slat_platform_api::legacy::{
    LogicalWindowId, OffSpaceWindowFacts, PassFacts, PassOrigin, SpaceId, WindowId, WindowWriting,
    apply_settled_layout_with_transitions,
};
use std::cell::RefCell;
use std::rc::Rc;

pub(super) struct ComputedBackgroundLayout {
    pub(super) report: LayoutPassReport,
    pub(super) begins: usize,
    pub(super) contents_len: usize,
    pub(super) gate: BackgroundPresentationGate,
    pub(super) place_targets: BTreeMap<WindowId, Rect>,
    pub(super) deferred_writes: Vec<super::bg_worker::BgPlannedWrite>,
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    #[cfg(test)]
    pub(in crate::engine_host) fn drain_background_space_layout(&mut self) {
        self.drain_background_space_layout_at(Instant::now());
    }

    pub(in crate::engine_host) fn drain_background_space_layout_at(&mut self, now: Instant) {
        if !self.bg_pipeline.has_dirty_spaces()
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
        while let Some(space) = self.bg_pipeline.take_next_dirty_space(now) {
            if self.bg_pipeline.is_layout_in_flight(space) {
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
                        slat_platform_api::legacy::DiagnosticLevel::Notice,
                        "background Space pre-layout deferred: Space inventory unreadable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
        for space in deferred {
            self.bg_pipeline.reinsert_dirty(space);
        }
        if let Some((space, screen_bounds)) = target {
            self.run_background_space_layout_async(space, screen_bounds, now);
            self.drain_background_space_events(now);
        }
    }

    pub(super) fn compute_background_layout(
        &mut self,
        space: SpaceId,
        screen_bounds: Rect,
        now: Instant,
    ) -> Option<ComputedBackgroundLayout> {
        let config = self.spaces.config().clone();
        let facts = self.collect_background_facts(space);
        let grace = self.control_grace();
        let registry_reader = RegistryReader::new(&self.desktop, &self.identity);
        let reader = BackgroundReader::new(registry_reader, facts);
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
            space_visibility: slat_platform_api::legacy::SpaceVisibility::Hidden,
            screen_bounds,
            offscreen_corner: config.offscreen_corner,
            standin_fade_out_duration_ms: config.standin_fade_out_duration_ms,
        };
        let (tree, memory) = self
            .spaces
            .layout_pass_state(Some(space), FocusOwner::None)?;
        let leaves = tree.all_leaves();
        let contents_len = leaves.len();
        let existing_proxies: BTreeSet<LogicalWindowId> = leaves
            .iter()
            .filter_map(|(_, window_id)| {
                (self.standins.presented(*window_id).is_some()
                    && memory.has_standin_proxy(*window_id))
                .then_some(*window_id)
            })
            .collect();
        let desktop_diagnostics = &self.desktop_diagnostics;
        let presentation = self.presentation.as_mut();
        let mut outcome = None;
        self.standins.with_background_space(
            space,
            &existing_proxies,
            gate.clone(),
            &mut |bg_standins| {
                let mut bg_presenter = StandInPresenterBridge::new(bg_standins);
                outcome = Some(apply_settled_layout_with_transitions(
                    &tree,
                    pass_facts,
                    &reader,
                    &writer,
                    desktop_diagnostics,
                    &mut bg_presenter,
                    memory,
                    presentation,
                    now,
                ));
            },
        );
        let (report, begins) = outcome.unwrap_or_else(|| (LayoutPassReport::default(), Vec::new()));
        let place_targets = place_targets.borrow().clone();
        let deferred_writes = planned_writes.borrow().clone();
        Some(ComputedBackgroundLayout {
            report,
            begins: begins.len(),
            contents_len,
            gate,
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
            slat_platform_api::legacy::DiagnosticLevel::Notice,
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
                slat_platform_api::legacy::DiagnosticLevel::Notice,
                "background Space pre-layout origin did not settle after bounded retries",
                fields,
                BTreeMap::new(),
            ));
        }
    }

    fn collect_background_facts(
        &self,
        space: SpaceId,
    ) -> BTreeMap<LogicalWindowId, OffSpaceWindowFacts> {
        let mut facts = BTreeMap::new();
        for (surface, value) in self.bg_pipeline.hydrated_facts_for_space(space) {
            if let Some(logical) = self.identity.logical_id_for_surface(surface) {
                facts.insert(logical, value);
            }
        }
        facts
    }
}
