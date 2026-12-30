//! End-to-end semantic tiling vertical slice (`PlatformEventConverger` ->
//! `CoreMachine` -> `PlatformEffectExecutor`).

use super::{EchoCheck, EffectExecutionSummary, PlatformEffectExecutor, PlatformEventConverger};
use slat_core::{
    CommandKind, CommandOutcome, CoreCommand, CoreLayoutParams, CoreMachine, DisplayId,
    FocusSnapshot, Rect, SpaceId,
};
use slat_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayInfo, LayoutConfig,
    LayoutPresentation, LiveWindow, PassOrigin, StandInPresenter, SurfaceId, WindowReading,
    WindowWriting,
};
use std::collections::BTreeMap;
use std::time::Instant;

/// Borrowed platform ports and timestamp for one semantic pipeline step.
pub(crate) struct SemanticExecutionContext<'a> {
    pub(crate) desktop: &'a dyn WindowReading,
    pub(crate) writer: &'a dyn WindowWriting,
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
        let params = CoreLayoutParams {
            space_padding: config.space_padding,
            container_padding: config.container_padding,
            ratio_presets: config.ratio_presets.clone(),
            ratio_step: config.ratio_step,
        };
        Self {
            converger: PlatformEventConverger::new(),
            core: CoreMachine::with_layout_params(params),
            executor: PlatformEffectExecutor::new(config),
        }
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

    pub(crate) fn ingest_topology(
        &mut self,
        generation: u64,
        displays: &[DisplayInfo],
        active_display: Option<DisplayId>,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> EffectExecutionSummary {
        let Some(event) = self
            .converger
            .converge_topology(generation, displays, active_display)
        else {
            return EffectExecutionSummary {
                skipped_unchanged: true,
                ..EffectExecutionSummary::default()
            };
        };
        let effects = self.core.handle_event(event);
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
        let Some(event) = self
            .converger
            .converge_window(generation, live, space, bundle_id, ctx.now)
        else {
            return EffectExecutionSummary {
                skipped_unchanged: true,
                ..EffectExecutionSummary::default()
            };
        };
        let effects = self.core.handle_event(event);
        self.run_effects(&effects, PassOrigin::Reconcile, ctx)
    }

    pub(crate) fn ingest_window_closed(
        &mut self,
        surface: SurfaceId,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> EffectExecutionSummary {
        let Some(event) = self.converger.converge_window_closed(surface) else {
            return EffectExecutionSummary {
                skipped_unchanged: true,
                ..EffectExecutionSummary::default()
            };
        };
        if let slat_core::CoreEvent::WindowClosed { id } = event {
            // ADR-0047 §5: retire any resident or in-flight stand-in when the
            // real window leaves management so no orphan stand-in remains.
            ctx.standins.retire(id);
            self.executor.forget_window(id);
        }
        let effects = self.core.handle_event(event);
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
        let live_focus = match ctx.desktop.focused_window() {
            Ok(Some(live)) => self.converger.logical_id_for_surface(live.id()),
            Ok(None) => None,
            Err(error) => {
                let mut fields = BTreeMap::new();
                fields.insert("error".into(), error.to_string());
                ctx.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    "semantic command focus read failed",
                    fields,
                    BTreeMap::new(),
                ));
                None
            }
        };
        let origin = match kind {
            CommandKind::Swap(_) | CommandKind::SwapSlots { .. } => PassOrigin::Swap,
            _ => PassOrigin::Command,
        };
        let command = CoreCommand::new(
            kind,
            FocusSnapshot {
                window: live_focus,
                active_display: self.core.active_display().cloned(),
                ..FocusSnapshot::default()
            },
        );
        let (outcome, effects) = self.core.handle_command(command);
        let summary = self.run_effects(&effects, origin, ctx);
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
        let Some(screen_bounds) = self.active_screen_bounds() else {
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
        };
        let summary = self.executor.execute_effects(
            effects,
            origin,
            screen_bounds,
            self.converger.identity(),
            ctx,
        );
        for &(id, frame) in &summary.written_frames {
            self.converger.arm_geometry_echo(id, frame, ctx.now);
        }
        summary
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
