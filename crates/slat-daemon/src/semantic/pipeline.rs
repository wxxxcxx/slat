//! End-to-end semantic tiling vertical slice (`PlatformEventConverger` ->
//! `CoreMachine` -> `PlatformEffectExecutor`).

use super::executor::EffectPassParams;
use super::{EchoCheck, EffectExecutionSummary, PlatformEffectExecutor, PlatformEventConverger};
use slat_core::{
    CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreLayoutParams, CoreMachine,
    DisplayId, FocusSnapshot, ProcessId, Rect, SpaceId, SpaceTarget,
};
use slat_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayInfo, LayoutConfig,
    LayoutPresentation, LiveWindow, PassOrigin, PointerWriting, SpaceSwitching, SpaceVisibility,
    StandInPresenter, SurfaceId, WindowReading, WindowSpaceMoving, WindowWriting,
};
use std::collections::BTreeMap;
use std::time::Instant;

/// Borrowed platform ports and timestamp for one semantic pipeline step.
pub(crate) struct SemanticExecutionContext<'a> {
    pub(crate) desktop: &'a dyn WindowReading,
    pub(crate) writer: &'a dyn WindowWriting,
    pub(crate) pointer: Option<&'a dyn PointerWriting>,
    pub(crate) space_switcher: Option<&'a dyn SpaceSwitching>,
    pub(crate) space_mover: Option<&'a dyn WindowSpaceMoving>,
    pub(crate) diagnostics: &'a dyn DiagnosticsReporting,
    pub(crate) standins: &'a mut dyn StandInPresenter,
    pub(crate) presentation: &'a mut dyn LayoutPresentation,
    pub(crate) now: Instant,
}

/// Connects platform event convergence, the pure [`CoreMachine`], and the
/// full-target [`PlatformEffectExecutor`] for the single-space tiling slice.
#[derive(Debug)]
pub(crate) struct SemanticTilingPipeline {
    converger: PlatformEventConverger,
    core: CoreMachine,
    executor: PlatformEffectExecutor,
}

impl SemanticTilingPipeline {
    pub(crate) fn new(config: LayoutConfig) -> Self {
        Self::with_warp_pointer_on_focus(config, false)
    }

    pub(crate) fn with_protected_pid(mut self, pid: ProcessId) -> Self {
        self.core.set_protected_pid(Some(pid));
        self
    }

    #[allow(dead_code)]
    pub(crate) fn with_own_pid(mut self, pid: ProcessId) -> Self {
        self.converger.set_own_pid(pid);
        self
    }

    #[allow(dead_code)]
    pub(crate) fn register_own_surface(&mut self, surface: SurfaceId) {
        self.converger.register_own_surface(surface);
    }

    #[allow(dead_code)]
    pub(crate) fn unregister_own_surface(&mut self, surface: SurfaceId) {
        self.converger.unregister_own_surface(surface);
    }

    pub(crate) fn with_warp_pointer_on_focus(config: LayoutConfig, warp: bool) -> Self {
        let params = CoreLayoutParams {
            space_padding: config.space_padding,
            container_padding: config.container_padding,
            ratio_presets: config.ratio_presets.clone(),
            ratio_step: config.ratio_step,
            focus_wrapping: config.focus_wrapping,
            warp_pointer_on_focus: warp,
        };
        Self {
            converger: PlatformEventConverger::new(),
            core: CoreMachine::with_layout_params(params)
                .with_protected_pid(ProcessId(std::process::id() as i32)),
            executor: PlatformEffectExecutor::new(config),
        }
    }

    pub(crate) fn with_rules(config: LayoutConfig, rules: slat_core::RuleSet) -> Self {
        let mut pipeline = Self::new(config);
        pipeline.core.set_rules(rules);
        pipeline
    }

    pub(crate) fn core(&self) -> &CoreMachine {
        &self.core
    }

    pub(crate) fn converger(&self) -> &PlatformEventConverger {
        &self.converger
    }

    /// Filter an incoming window geometry notification through echo
    /// suppression before it can trigger any downstream reconcile or core
    /// event (ADR-0048 Guarantee #4).
    pub(crate) fn ingest_geometry_notification(
        &mut self,
        surface: SurfaceId,
        observed_frame: Rect,
        now: Instant,
    ) -> EchoCheck {
        self.converger
            .check_geometry_echo(surface, observed_frame, now)
    }

    /// Ingest a system focus notification after filtering self-induced
    /// activation echoes (ADR-0048 Guarantee #4). Any layout effects emitted
    /// by the core (e.g. Maximize auto-exit on sibling focus) are executed.
    pub(crate) fn ingest_focus_changed(
        &mut self,
        surface: Option<SurfaceId>,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> (EchoCheck, EffectExecutionSummary) {
        let Some(world) = self.converger.converge_focus_changed(surface, ctx.now) else {
            return (EchoCheck::Absorbed, EffectExecutionSummary::default());
        };
        let effects = self.core.apply_facts(&world);
        let summary = self.run_effects(&effects, PassOrigin::Reconcile, ctx);
        (EchoCheck::NotAnEcho, summary)
    }

    pub(crate) fn ingest_topology(
        &mut self,
        generation: u64,
        displays: &[DisplayInfo],
        active_display: Option<DisplayId>,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> EffectExecutionSummary {
        let Some(world) = self
            .converger
            .converge_topology(generation, displays, active_display)
        else {
            return EffectExecutionSummary {
                skipped_unchanged: true,
                ..EffectExecutionSummary::default()
            };
        };
        let effects = self.core.apply_facts(&world);
        self.run_effects(&effects, PassOrigin::Reconcile, ctx)
    }

    pub(crate) fn ingest_window(
        &mut self,
        generation: u64,
        live: &LiveWindow,
        space: SpaceId,
        bundle_id: Option<String>,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> EffectExecutionSummary {
        let Some((logical_id, is_new, world)) = self
            .converger
            .converge_window(generation, live, space, bundle_id, ctx.now)
        else {
            return EffectExecutionSummary {
                skipped_unchanged: true,
                ..EffectExecutionSummary::default()
            };
        };
        if is_new && let Some(frame) = live.frame {
            self.executor
                .record_original_frame_if_absent(logical_id, frame);
        }
        let effects = self.core.apply_facts(&world);
        self.run_effects(&effects, PassOrigin::Reconcile, ctx)
    }

    pub(crate) fn ingest_window_closed(
        &mut self,
        surface: SurfaceId,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> EffectExecutionSummary {
        let Some((id, world)) = self.converger.converge_window_closed(surface) else {
            return EffectExecutionSummary {
                skipped_unchanged: true,
                ..EffectExecutionSummary::default()
            };
        };
        // ADR-0047 §5: retire any resident or in-flight stand-in when the
        // real window leaves management so no orphan stand-in remains.
        ctx.standins.retire(id);
        self.executor.forget_window(id);
        let effects = self.core.apply_facts(&world);
        self.run_effects(&effects, PassOrigin::Reconcile, ctx)
    }

    /// Dispatch a semantic command after synchronously refreshing live focus
    /// truth from `ctx.desktop.focused_window()` (fail-closed with bounded
    /// diagnostic when unreadable).
    pub(crate) fn dispatch_command(
        &mut self,
        kind: CommandKind,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> (CommandOutcome, EffectExecutionSummary) {
        let is_system_window_action = matches!(
            kind,
            CommandKind::CloseWindow | CommandKind::Fullscreen(_) | CommandKind::Minimize
        );
        let (live_focus, focused_is_full_screen) = match ctx.desktop.focused_window() {
            Ok(Some(live)) => {
                let logical = if is_system_window_action {
                    Some(
                        self.converger
                            .resolve_or_register_surface(live.id(), live.window.pid),
                    )
                } else {
                    self.converger.logical_id_for_surface(live.id())
                };
                let is_fs = if matches!(kind, CommandKind::Fullscreen(_)) {
                    let from_control = match ctx.desktop.control_state(live.id()) {
                        Ok(Some(state)) => state.is_full_screen,
                        Ok(None) => false,
                        Err(error) => {
                            let mut fields = BTreeMap::new();
                            fields.insert("window".into(), live.id().0.to_string());
                            fields.insert("error".into(), error.to_string());
                            ctx.diagnostics.report(DiagnosticEvent::new(
                                DiagnosticLevel::Notice,
                                "semantic fullscreen control state read failed",
                                fields,
                                BTreeMap::new(),
                            ));
                            false
                        }
                    };
                    Some(live.is_full_screen || from_control)
                } else {
                    None
                };
                (logical, is_fs)
            }
            Ok(None) => (None, None),
            Err(error) => {
                let mut fields = BTreeMap::new();
                fields.insert("error".into(), error.to_string());
                ctx.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    "semantic command focus read failed",
                    fields,
                    BTreeMap::new(),
                ));
                if matches!(kind, CommandKind::Focus(_)) {
                    return (
                        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                        EffectExecutionSummary::default(),
                    );
                }
                (None, None)
            }
        };
        let (frontmost_pid, frontmost_bundle_id, frontmost_executable_name) =
            if matches!(kind, CommandKind::QuitApp) {
                match ctx.desktop.frontmost_application() {
                    Ok(Some(app)) => (
                        Some(ProcessId(app.pid)),
                        app.bundle_identifier,
                        app.executable_name,
                    ),
                    Ok(None) => (None, None, None),
                    Err(error) => {
                        let mut fields = BTreeMap::new();
                        fields.insert("error".into(), error.to_string());
                        ctx.diagnostics.report(DiagnosticEvent::new(
                            DiagnosticLevel::Notice,
                            "semantic frontmost application read failed",
                            fields,
                            BTreeMap::new(),
                        ));
                        (None, None, None)
                    }
                }
            } else {
                (None, None, None)
            };
        // ADR-0039: accumulate rapid relative SwitchSpace steps from the
        // platform's in-flight transition target below the semantic boundary.
        let kind = self.chain_in_flight_space_step(kind);
        let origin = match kind {
            CommandKind::Swap(_) | CommandKind::SwapSlots { .. } => PassOrigin::Swap,
            _ => PassOrigin::Command,
        };
        let is_toggle_floating = matches!(kind, CommandKind::ToggleFloating);
        let was_tiling_enabled = self.core.is_tiling_enabled();
        let is_toggle_tiling = matches!(kind, CommandKind::ToggleTiling);
        let command = CoreCommand::new(
            kind,
            FocusSnapshot {
                window: live_focus,
                frontmost_pid,
                frontmost_bundle_id,
                frontmost_executable_name,
                focused_is_full_screen,
                active_display: self.core.active_display().cloned(),
            },
        );
        let (outcome, effects) = self.core.handle_command(command);
        // When ToggleFloating moves a tiled window (including the sole tiled
        // window parked as a Snapshot Proxy) to floating, release/unpark it
        // BEFORE running Raise/Focus so we never activate a parked window
        // covered by its resident stand-in.
        let mut pre_released = Vec::new();
        if is_toggle_floating
            && matches!(outcome, CommandOutcome::Applied { changed: true })
            && let Some(toggled_id) = live_focus
            && self
                .core
                .active_space()
                .and_then(|space| self.core.floating_layer(space))
                .is_some_and(|layer| layer.contains(toggled_id))
            && let Some(bounds) = self.active_screen_bounds()
            && self
                .executor
                .release_from_tiling(toggled_id, bounds, self.converger.identity(), ctx)
        {
            pre_released.push(toggled_id);
        }
        let mut summary = self.run_effects(&effects, origin, ctx);
        if is_toggle_tiling && was_tiling_enabled && !self.core.is_tiling_enabled() {
            let bounds = self.active_screen_bounds().unwrap_or_default();
            self.executor.restore_all_on_toggle_off(
                bounds,
                self.converger.identity(),
                ctx,
                &mut summary,
            );
        }
        summary.released_proxies.extend(pre_released);
        (outcome, summary)
    }

    fn run_effects(
        &mut self,
        effects: &[slat_core::Effect],
        origin: PassOrigin,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> EffectExecutionSummary {
        if effects.is_empty() {
            return EffectExecutionSummary {
                skipped_unchanged: true,
                ..EffectExecutionSummary::default()
            };
        }
        let has_place = effects
            .iter()
            .any(|effect| matches!(effect, slat_core::Effect::Place { .. }));
        let screen_bounds = match self.active_screen_bounds() {
            Some(bounds) => bounds,
            None if !has_place => Rect::default(),
            None => {
                let mut fields = BTreeMap::new();
                fields.insert("deferred_effects".into(), effects.len().to_string());
                ctx.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    "semantic effects deferred: no active screen bounds",
                    fields,
                    BTreeMap::new(),
                ));
                return EffectExecutionSummary {
                    skipped_unchanged: false,
                    deferred_effects: effects.len(),
                    ..EffectExecutionSummary::default()
                };
            }
        };
        let space_visibility = self.place_space_visibility(effects);
        let in_flight = self.converger.in_flight_space_target();
        let summary = self.executor.execute_effects(
            effects,
            EffectPassParams {
                origin,
                space_visibility,
                screen_bounds,
                displays: self.core.displays(),
                in_flight_origin: in_flight,
                identity: self.converger.identity(),
            },
            ctx,
        );
        if let Some(target) = summary.superseded_space_target {
            self.converger.begin_space_transition(target);
        } else if !summary.switched_spaces.is_empty() {
            self.converger.clear_space_transition();
        }
        for &(id, frame) in &summary.written_frames {
            self.converger.arm_geometry_echo(id, frame, ctx.now);
        }
        for &id in &summary.activated_windows {
            self.converger.arm_focus_echo(id, ctx.now);
        }
        summary
    }

    fn chain_in_flight_space_step(&self, kind: CommandKind) -> CommandKind {
        let Some(in_flight) = self.converger.in_flight_space_target() else {
            return kind;
        };
        let CommandKind::SwitchSpace(ref target) = kind else {
            return kind;
        };
        if !matches!(target, SpaceTarget::Step(_) | SpaceTarget::StepWrap(_)) {
            return kind;
        }
        let infos: Vec<DisplayInfo> = self
            .core
            .displays()
            .iter()
            .map(slat_core::DisplaySpaces::to_display_info)
            .collect();
        let Some(display_id) = self
            .core
            .active_display()
            .cloned()
            .or_else(|| infos.first().map(|d| d.id.clone()))
        else {
            return kind;
        };
        match slat_core::resolve_space_target_from(&infos, &display_id, target, Some(in_flight)) {
            Some(resolved) => CommandKind::SwitchSpace(SpaceTarget::Id(resolved.space)),
            None => kind,
        }
    }

    fn place_space_visibility(&self, effects: &[slat_core::Effect]) -> SpaceVisibility {
        let visible = self.core.visible_spaces();
        if visible.is_empty() {
            return SpaceVisibility::Visible;
        }
        let any_visible = effects.iter().any(|effect| match effect {
            slat_core::Effect::Place { id, .. } => self
                .core
                .window_facts(*id)
                .is_some_and(|facts| visible.contains(&facts.space)),
            _ => false,
        });
        if any_visible {
            SpaceVisibility::Visible
        } else {
            SpaceVisibility::Hidden
        }
    }

    fn active_screen_bounds(&self) -> Option<Rect> {
        let active_space = self.core.active_space();
        if let Some(space) = active_space
            && let Some(display) = self
                .core
                .displays()
                .iter()
                .find(|display| display.current_space == Some(space))
        {
            return Some(display.visible_frame);
        }
        self.core
            .displays()
            .first()
            .map(|display| display.visible_frame)
    }
}
