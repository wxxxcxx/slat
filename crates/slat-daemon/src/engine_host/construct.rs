use super::*;
use slat_platform_api::legacy::FrameAnimationSpec;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop + Clone + 'static,
    W: WindowWriting + Clone + 'static,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    #[cfg(test)]
    pub(crate) fn new(
        config: LayoutConfig,
        dependencies: EngineHostDependencies<D, W, G, S>,
    ) -> Self {
        let platform = super::platform::HostPlatform {
            desktop: dependencies.desktop.clone(),
            writer: dependencies.writer.clone(),
        };
        Self::build_host(
            config,
            dependencies,
            Box::new(platform),
            false,
            DesiredWriteBuffer::default(),
        )
    }

    /// Shared constructor: `engine_writes_geometry` selects the production
    /// `write_desired` path (true) or the legacy WindowWriting path kept for
    /// unit tests and probes (false).
    pub(super) fn build_host(
        config: LayoutConfig,
        dependencies: EngineHostDependencies<D, W, G, S>,
        platform: Box<dyn slat_platform_api::Platform>,
        engine_writes_geometry: bool,
        desired_writes: DesiredWriteBuffer,
    ) -> Self {
        let space_switch_animation = config.space_switch_animation;
        let space_stretch_duration_ms = config.space_stretch_duration_ms;
        // The one presentation decision point (ADR-0042): which strategy
        // `layoutTransitionAnimation` selects, evaluated exactly once —
        // runtime never re-reads the config. ADR-0044: the composite runs the
        // dual path — fitting targets write directly with animation intent
        // (the `windowFrameAnimation` grant), parked windows fly their covers
        // on the same engine timeline (ADR-0046, Item #155). The same
        // resolution also fixes the timeline's duration, so the two can never
        // disagree about whether (and how fast) layout animation exists: a
        // disabled switch or a zero `layoutTransitionDurationMs` resolves to
        // no spec and to `InstantPresentation`.
        let frame_animation_spec = FrameAnimationSpec::from_layout_config(&config);
        let presentation: Box<dyn slat_platform_api::legacy::InterruptibleLayoutPresentation> =
            if frame_animation_spec.is_some() {
                Box::new(slat_platform_api::legacy::NativeAnim::default())
            } else {
                Box::new(slat_platform_api::legacy::InstantPresentation)
            };
        let backdrop_presentation = BackdropPresentationSpec::from_config(&config.backdrop);
        let controls_presentation =
            slat_platform_api::legacy::StandInControlsPresentationSpec::from_config(
                &config.standin_controls,
            );
        // The Space Toast is resolved per landing, not once at startup: a
        // `toast.enabled`/`durationMs` change applies without a restart. The
        // edge starts empty, so the startup Space is not announced.
        let space_toast = toast::SpaceToastEdge::new();
        let EngineHostDependencies {
            desktop,
            writer,
            diagnostics,
            desktop_diagnostics,
            observer,
            events,
            pointer,
            stage_manager,
            ui,
            profile_store,
        } = dependencies;
        let loaded = profile_store.load();
        if let Some(diagnostic) = loaded.diagnostic {
            let mut fields = BTreeMap::new();
            fields.insert("reason".into(), diagnostic.reason);
            diagnostics.report(DiagnosticEvent::new(
                diagnostic.level,
                diagnostic.message,
                fields,
                BTreeMap::new(),
            ));
        }
        let own_pid = slat_platform_api::legacy::ProcessId(std::process::id() as i32);
        let mut engine_config = slat_engine::EngineConfig::new(own_pid);
        // Ticket 07a1: live geometry writes run through `Engine::converge`
        // from the derived desired state; the legacy test seam keeps the old
        // write path until the full state switch lands.
        engine_config.write_desired = engine_writes_geometry;
        let engine =
            slat_engine::Engine::with_config(platform::LivePlatform::new(platform), engine_config);
        let core_layout_params = slat_core::CoreLayoutParams {
            space_padding: config.space_padding,
            container_padding: config.container_padding,
            ratio_presets: config.ratio_presets.clone(),
            ratio_step: config.ratio_step,
            focus_wrapping: config.focus_wrapping,
            warp_pointer_on_focus: false,
        };
        let mut host = Self {
            facts: EngineFacts::new(),
            spaces: KnownSpaces::with_slot_profiles(config, loaded.profiles),
            identity: crate::identity::WindowIdentityRegistry::new(),
            handover_tracker: crate::identity::SpaceHandoverTracker::new(),
            focus_guard: FocusGuard::default(),
            window_limits_availability_reported: false,
            desktop,
            writer,
            diagnostics,
            desktop_diagnostics,
            observer,
            events,
            pointer,
            stage_manager,
            standins: ui.standins,
            scheduler: ReconcileScheduler::new(),
            completed_reconciles: 0,
            managed_processes: Vec::new(),
            presentation_port: {
                let mut presentation = ui.presentation;
                presentation.set_standin_controls_enabled(controls_presentation.enabled);
                presentation
            },
            backdrop_presentation,
            profile_store: profile_store.clone(),
            split_handle_drag: SplitHandleDrag::default(),
            split_handle_profile_changed: false,
            split_handle_follow: None,
            slot_drag_lift: None,
            presentation,
            frame_animation_spec: frame_animation_spec.unwrap_or(FrameAnimationSpec::DISABLED),
            slot_drag: None,
            slot_drag_hover: None,
            overlay_reveal: OverlayReveal::default(),
            slot_handle_hovered: None,
            last_overlay_reveal_pointer: None,
            overlay_reveal_probe_dirty: true,
            drag_gate_producers: DragGateProducers::default(),
            #[cfg(debug_assertions)]
            e2e_drag_gate_debug_producer: false,
            native_press: None,
            native_press_reported_overdue: false,
            desktop_io_enabled: true,
            layout_deferred: false,
            floating_geometry_settling: false,
            floating_settle: None,
            session_poll: SessionPoll::default(),
            last_liveness_poll: None,
            vanished_surfaces: BTreeMap::new(),
            snapshot_gate_deferrals: 0,
            engine,
            shadow_stats: slat_engine::ShadowDiffStats::default(),
            converged: false,
            core: slat_core::CoreMachine::with_layout_params(core_layout_params),
            world_live: BTreeMap::new(),
            world_constraints: BTreeMap::new(),
            world_displays: Vec::new(),
            core_placements: BTreeMap::new(),
            core_intents: Vec::new(),
            desired_writes,
            engine_writes_geometry,
            appeared_write_confirmations: BTreeMap::new(),
            #[cfg(debug_assertions)]
            e2e_live_focused_window: None,
            #[cfg(debug_assertions)]
            e2e_geometry_outcomes: VecDeque::new(),
            restore_outcome: None,
            restore_runner: None,
            pending_maximize_standin_settle: BTreeMap::new(),
            maximize_exits: MaximizeExitTriggers::default(),
            parked_rescue: ParkedRescue::default(),
            control_grace: ControlGrace::empty(),
            bg_pipeline: space::bg_pipeline::BackgroundSpacePipeline::default(),
            rule_set: RuleSet::default(),
            space_switch: SpaceSwitchSequencer::new(
                space_switch_animation,
                space_stretch_duration_ms,
            ),
            space_toast,
            rule_ledgers: RuleLedgers::new(),
        };
        // Share the Control Action Grace fact with the stand-in presentation
        // side: one construction-time handle bind, no pushed copy, no sync.
        let control_grace = host.control_grace.clone();
        host.standins
            .bind_presentation_suppression(Rc::new(control_grace));
        host.standins
            .set_controls_enabled(controls_presentation.enabled);
        host
    }
}

impl<D, W, G, S> EngineHost<D, EngineWindowWriter<W>, G, S>
where
    D: super::EngineDesktop + Clone + 'static,
    W: WindowWriting + Clone + 'static,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Construct the production host over the injected `Platform` seam. The
    /// implementation package's writer is wrapped so every geometry write is
    /// captured into the desired state and issued by `Engine::converge`.
    #[cfg(test)]
    pub(crate) fn new_with_platform(
        config: LayoutConfig,
        dependencies: EngineHostDependencies<D, W, G, S>,
        platform: Box<dyn slat_platform_api::Platform>,
    ) -> Self {
        Self::new_with_platform_and_writes(
            config,
            dependencies,
            platform,
            DesiredWriteBuffer::default(),
        )
    }

    /// [`Self::new_with_platform`] over a desired-write buffer shared with the
    /// stand-in host's writer, so its resize-park writes also enter the
    /// derived desired state.
    pub(crate) fn new_with_platform_and_writes(
        config: LayoutConfig,
        dependencies: EngineHostDependencies<D, W, G, S>,
        platform: Box<dyn slat_platform_api::Platform>,
        desired_writes: DesiredWriteBuffer,
    ) -> Self {
        let EngineHostDependencies {
            desktop,
            writer,
            diagnostics,
            desktop_diagnostics,
            observer,
            events,
            pointer,
            stage_manager,
            ui,
            profile_store,
        } = dependencies;
        let wrapped = EngineWindowWriter::new(writer, std::sync::Arc::clone(&desired_writes));
        let dependencies = EngineHostDependencies {
            desktop,
            writer: wrapped,
            diagnostics,
            desktop_diagnostics,
            observer,
            events,
            pointer,
            stage_manager,
            ui,
            profile_store,
        };
        Self::build_host(config, dependencies, platform, true, desired_writes)
    }
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Install the background Space worker adapter (production:
    /// `ThreadedBgSpaceWorker`; tests: `InlineBgSpaceWorker` or fake).
    pub(crate) fn with_bg_worker(mut self, worker: Box<dyn BackgroundSpaceWorker>) -> Self {
        self.bg_pipeline.set_worker(worker);
        self
    }

    /// Shares the daemon's Space-switch override slot with this host so a
    /// completed switch's tail can see whether a newer, different target is
    /// waiting (ADR-0039 revision). Read-only: only the engine loop takes and
    /// clears the slot, immediately before dispatching it.
    pub(crate) fn set_pending_switch_slot(&mut self, slot: Rc<RefCell<Option<KeyBinding>>>) {
        self.space_switch.pending_switch_slot = Some(slot);
    }

    /// Whether the override slot holds a switch request that resolves to a
    /// Space other than `confirmed`. The comparison resolves the pending
    /// request against the same display inventory this switch used, so an
    /// index target maps through the order the switch itself was resolved
    /// with. An unresolvable pending request counts as superseding: its own
    /// dispatch will report the failure, and the tail for the confirmed Space
    /// would still be wasted work.
    ///
    /// This decides the tail skip only. The gesture transport is
    /// step-relative, so the pending switch itself is dispatched from the
    /// *confirmed* state — after this switch's readback has run to its own
    /// settle — never from a mid-transition Space.
    pub(super) fn pending_switch_supersedes(
        &self,
        confirmed: SpaceId,
        displays: &[DisplayInfo],
        focus_display_id: &DisplayId,
    ) -> bool {
        let Some(slot) = &self.space_switch.pending_switch_slot else {
            return false;
        };
        let binding = slot.borrow();
        let Some(binding) = binding.as_ref() else {
            return false;
        };
        let HotkeyCommand::SwitchSpace(target) = &binding.command else {
            return false;
        };
        match slat_platform_api::legacy::resolve_space_target_from(
            displays,
            focus_display_id,
            target,
            Some(confirmed),
        ) {
            Some(resolved) => resolved.space != confirmed,
            None => true,
        }
    }

    /// Resolve multiple accumulated relative `alt+[` / `alt+]` steps against
    /// the focus display's Space strip, starting from any in-flight switch
    /// target before falling back to the live current Space.
    pub(crate) fn resolve_multi_step_space(&self, steps: isize, wrap: bool) -> Option<SpaceId> {
        if steps == 0 {
            return None;
        }
        let displays = self.desktop.displays().ok()?;
        let focus_display = self.focus_display(&displays)?;
        let step = if steps > 0 {
            slat_platform_api::legacy::SpaceStep::Next
        } else {
            slat_platform_api::legacy::SpaceStep::Prev
        };
        let mut cursor = self
            .space_switch
            .in_flight_switch_target
            .filter(|space| {
                focus_display
                    .spaces
                    .as_ref()
                    .is_some_and(|spaces| spaces.iter().any(|s| s.id == *space))
            })
            .or(focus_display.current_space)?;
        for _ in 0..steps.unsigned_abs() {
            cursor = slat_platform_api::legacy::adjacent_space_with_wrap(
                &focus_display,
                cursor,
                step,
                wrap,
            )
            .unwrap_or(cursor);
        }
        Some(cursor)
    }

    /// Installs the window-rule configuration this daemon reads at startup.
    ///
    /// The first readable inventory (the baseline) decides which windows
    /// existed before the daemon started. With `adoptExisting = false` they
    /// are marked not adopted; with `true`, only the ones on a currently
    /// visible Space are left for rule evaluation (ADR-0034).
    pub(crate) fn set_rule_set(&mut self, rule_set: RuleSet) {
        self.rule_ledgers.reset_baseline();
        self.rule_set = rule_set;
    }
}
