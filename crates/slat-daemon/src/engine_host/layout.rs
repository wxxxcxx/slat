use super::*;
use slat_platform_api::legacy::{LogicalWindowId, SpaceVisibility};

/// Where the unified tiling layout entry reads window facts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) enum LayoutFactSource {
    /// Read live window frames and limits from the desktop adapter.
    Live,
    /// Use cached facts in `LayoutMemory` without blocking on live AX reads.
    /// `interactive` tags writes that originate from a pointer gesture commit.
    Cached { interactive: bool },
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(super) fn apply_current_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        let _ = self.apply_tiling_layout_for(
            &display,
            LayoutFactSource::Live,
            slat_platform_api::legacy::PassOrigin::Command,
            SpaceVisibility::Visible,
            &BTreeSet::new(),
        );
    }

    pub(super) fn apply_current_layout_for_swap(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        let _ = self.apply_tiling_layout_for(
            &display,
            LayoutFactSource::Live,
            slat_platform_api::legacy::PassOrigin::Swap,
            SpaceVisibility::Visible,
            &BTreeSet::new(),
        );
    }

    pub(super) fn apply_reflow_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        let _ = self.apply_tiling_layout_for(
            &display,
            LayoutFactSource::Cached { interactive: true },
            slat_platform_api::legacy::PassOrigin::Command,
            SpaceVisibility::Visible,
            &BTreeSet::new(),
        );
    }

    pub(super) fn apply_interactive_layout(&mut self) -> Option<LayoutPassReport> {
        let display = self.target_display()?;
        self.apply_tiling_layout_for(
            &display,
            LayoutFactSource::Cached { interactive: true },
            slat_platform_api::legacy::PassOrigin::Command,
            SpaceVisibility::Visible,
            &BTreeSet::new(),
        )
    }

    pub(super) fn apply_layout_for(
        &mut self,
        display: &DisplayInfo,
        origin: slat_platform_api::legacy::PassOrigin,
    ) {
        let _ = self.apply_tiling_layout_for(
            display,
            LayoutFactSource::Live,
            origin,
            SpaceVisibility::Visible,
            &BTreeSet::new(),
        );
    }

    /// The single unified tiling layout entry: every foreground layout pass
    /// (whether reading live facts or cached `LayoutMemory`) flows through the
    /// same gates, presentation strategy, landing sink, and post-pass tail.
    pub(in crate::engine_host) fn apply_tiling_layout_for(
        &mut self,
        display: &DisplayInfo,
        source: LayoutFactSource,
        origin: slat_platform_api::legacy::PassOrigin,
        space_visibility: SpaceVisibility,
        write_through: &BTreeSet<LogicalWindowId>,
    ) -> Option<LayoutPassReport> {
        self.apply_tiling_layout_for_space(
            None,
            display,
            source,
            origin,
            space_visibility,
            write_through,
        )
    }

    pub(in crate::engine_host) fn apply_tiling_layout_for_space(
        &mut self,
        space: Option<slat_platform_api::legacy::SpaceId>,
        display: &DisplayInfo,
        source: LayoutFactSource,
        origin: slat_platform_api::legacy::PassOrigin,
        space_visibility: SpaceVisibility,
        write_through: &BTreeSet<LogicalWindowId>,
    ) -> Option<LayoutPassReport> {
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled {
            return None;
        }
        if self.split_handle_drag.is_active() || self.slot_drag_lift.is_some() {
            let reason = if self.split_handle_drag.is_active() {
                "layout pass deferred while the split handle drag is live"
            } else {
                "layout pass deferred while the slot drag lift is live"
            };
            self.diagnostics.report(DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Notice,
                reason,
                BTreeMap::new(),
                BTreeMap::new(),
            ));
            return None;
        }
        let target_space = space.or_else(|| self.spaces.current_space());
        if target_space.is_some_and(|id| self.space_is_maximizing(id)) {
            if let Some(id) = target_space {
                self.apply_maximize_layout_in_space(id, display);
            }
            return None;
        }
        let facts = slat_platform_api::legacy::PassFacts {
            origin,
            space_visibility,
            screen_bounds: display.visible_frame,
            offscreen_corner: self.spaces.config().offscreen_corner,
            standin_fade_out_duration_ms: self.spaces.config().standin_fade_out_duration_ms,
        };
        if matches!(
            source,
            LayoutFactSource::Live | LayoutFactSource::Cached { interactive: false }
        ) {
            self.apply_world_facts_at_snapshot_gate();
        }
        let pass_now = Instant::now();
        let recorder = std::sync::Arc::new(std::sync::Mutex::new(
            platform::WorldReadAccumulator::default(),
        ));
        let registry_reader = registry_ports::RegistryReader::with_world_reads(
            &self.desktop,
            &self.identity,
            &self.world_constraints,
            std::sync::Arc::clone(&recorder),
        );
        let (report, begins) = match source {
            LayoutFactSource::Live => {
                let writer =
                    control_grace_writer(&self.writer, &self.identity, self.control_grace());
                match self
                    .spaces
                    .layout_pass_targets(space, display.visible_frame)
                {
                    Some((targets, config, memory)) => {
                        let mut standins = StandInPresenterBridge::new(&mut self.standins);
                        slat_platform_api::legacy::apply_settled_targets_with_transitions(
                            &targets,
                            &config,
                            facts,
                            &registry_reader,
                            &writer,
                            &self.desktop_diagnostics,
                            &mut standins,
                            memory,
                            self.presentation.as_mut(),
                            pass_now,
                        )
                    }
                    None => (LayoutPassReport::default(), Vec::new()),
                }
            }
            LayoutFactSource::Cached { interactive: true } => {
                let writer = interactive_control_grace_writer(
                    &self.writer,
                    &self.identity,
                    self.control_grace(),
                );
                match self.spaces.layout_pass_state(space, self.focus_owner()) {
                    Some((tree, memory)) => {
                        let mut standins = StandInPresenterBridge::new(&mut self.standins);
                        slat_platform_api::legacy::apply_interactive_layout_with_presentation(
                            &tree,
                            facts,
                            &writer,
                            &self.desktop_diagnostics,
                            &mut standins,
                            memory,
                            self.presentation.as_mut(),
                            write_through,
                            Some(&registry_reader),
                        )
                    }
                    None => (LayoutPassReport::default(), Vec::new()),
                }
            }
            LayoutFactSource::Cached { interactive: false } => {
                let writer =
                    control_grace_writer(&self.writer, &self.identity, self.control_grace());
                match self.spaces.layout_pass_state(space, self.focus_owner()) {
                    Some((tree, memory)) => {
                        let mut standins = StandInPresenterBridge::new(&mut self.standins);
                        slat_platform_api::legacy::apply_interactive_layout_with_presentation(
                            &tree,
                            facts,
                            &writer,
                            &self.desktop_diagnostics,
                            &mut standins,
                            memory,
                            self.presentation.as_mut(),
                            write_through,
                            Some(&registry_reader),
                        )
                    }
                    None => (LayoutPassReport::default(), Vec::new()),
                }
            }
        };
        drop(registry_reader);
        if let Ok(reads) = recorder.lock() {
            self.merge_world_reads(&reads);
        }
        self.finish_layout_pass(&report, &begins, pass_now);
        #[cfg(debug_assertions)]
        if matches!(source, LayoutFactSource::Cached { interactive: true }) {
            self.report_probe_interactive_layout(&report, begins.len());
        }
        self.mark_overlay_stack_dirty();
        self.present_current_interaction();
        self.defer_layout_if_unreadable(&report);
        Some(report)
    }

    #[cfg(debug_assertions)]
    fn report_probe_interactive_layout(&self, report: &LayoutPassReport, begins: usize) {
        if crate::debug_seam::system_probe_window_ids().is_none() {
            return;
        }
        let written = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .count();
        let mut fields = std::collections::BTreeMap::new();
        fields.insert("written".into(), written.to_string());
        fields.insert("begins".into(), begins.to_string());
        self.diagnostics.report(DiagnosticEvent::new(
            slat_platform_api::legacy::DiagnosticLevel::Notice,
            "probe interactive layout",
            fields,
            std::collections::BTreeMap::new(),
        ));
    }

    pub(super) fn defer_layout_if_unreadable(&mut self, report: &LayoutPassReport) {
        if report.unreadable_windows.is_empty() {
            return;
        }
        self.layout_deferred = true;
        self.scheduler
            .mark_dirty(slat_engine::DirtyReason::LayoutFactsUnreadable);
    }

    pub(crate) fn layout_deferred(&self) -> bool {
        self.layout_deferred
    }
}
