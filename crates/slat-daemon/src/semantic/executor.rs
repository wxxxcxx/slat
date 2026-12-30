//! Platform effect executor consuming full-target `Effect::Place` declarations
//! from `slat-core::CoreMachine`, diffing against the last dispatched targets,
//! and delegating landed writes and ADR-0047 stand-in flights to
//! `slat_domain::apply_settled_targets_with_transitions`.

use super::SemanticExecutionContext;
use crate::identity::WindowIdentityRegistry;
use slat_core::{Effect, LogicalWindowId, Rect};
use slat_domain::{
    DiagnosticEvent, DiagnosticLevel, DisplayId, LayoutConfig, LayoutMemory, LayoutPassReport,
    LayoutWindowStatus, LiveWindow, PassFacts, PassOrigin, Point, PresentationBegin, ReadError,
    SpaceVisibility, WindowFilterOptions, WindowId, WindowLimits, WindowReading, WindowWriteError,
    WindowWriting, WriteIntent,
};
use std::collections::BTreeMap;

/// Summary of executing one batch of semantic [`Effect`]s.
#[derive(Debug, Default)]
pub(crate) struct EffectExecutionSummary {
    pub(crate) skipped_unchanged: bool,
    pub(crate) unsupported_effects: usize,
    pub(crate) deferred_effects: usize,
    pub(crate) report: Option<LayoutPassReport>,
    pub(crate) begins: Vec<PresentationBegin>,
    pub(crate) written_frames: Vec<(LogicalWindowId, Rect)>,
}

/// Executes declarative [`Effect::Place`] targets with full-target diffing,
/// `LayoutMemory` reconciliation, `WindowLimits` three-state rendering, and
/// ADR-0047 stand-in flights.
#[derive(Debug, Default)]
pub(crate) struct PlatformEffectExecutor {
    config: LayoutConfig,
    last_targets: BTreeMap<LogicalWindowId, Rect>,
    memory: LayoutMemory,
}

impl PlatformEffectExecutor {
    pub(crate) fn new(config: LayoutConfig) -> Self {
        Self {
            config,
            last_targets: BTreeMap::new(),
            memory: LayoutMemory::default(),
        }
    }

    pub(crate) fn forget_window(&mut self, id: LogicalWindowId) {
        self.last_targets.remove(&id);
        self.memory.forget(id);
    }

    /// Consume `effects`, diff full-target `Place` declarations against the
    /// previous pass, and execute any changes through the existing ADR-0047
    /// stand-in / three-state rendering pipeline.
    pub(crate) fn execute_effects(
        &mut self,
        effects: &[Effect],
        origin: PassOrigin,
        screen_bounds: Rect,
        identity: &WindowIdentityRegistry,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> EffectExecutionSummary {
        let mut targets = Vec::new();
        let mut unsupported_effects = 0usize;
        for effect in effects {
            match effect {
                Effect::Place { id, frame } => targets.push((*id, *frame)),
                other => {
                    unsupported_effects += 1;
                    let mut fields = BTreeMap::new();
                    fields.insert("effect".into(), format!("{other:?}"));
                    ctx.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Notice,
                        "semantic effect not yet handled by single-space executor",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
        if targets.is_empty() {
            return EffectExecutionSummary {
                skipped_unchanged: unsupported_effects == 0,
                unsupported_effects,
                ..EffectExecutionSummary::default()
            };
        }

        let next_map: BTreeMap<LogicalWindowId, Rect> = targets.iter().copied().collect();
        let all_recorded = targets
            .iter()
            .all(|(id, _)| self.memory.applied_effect(*id).is_some());
        if next_map == self.last_targets && all_recorded {
            return EffectExecutionSummary {
                skipped_unchanged: true,
                unsupported_effects,
                ..EffectExecutionSummary::default()
            };
        }

        let facts = PassFacts {
            origin,
            space_visibility: SpaceVisibility::Visible,
            screen_bounds,
            offscreen_corner: self.config.offscreen_corner,
            standin_fade_out_duration_ms: self.config.standin_fade_out_duration_ms,
        };
        let reader = IdentityWindowReader {
            desktop: ctx.desktop,
            identity,
        };
        let translated_writer = IdentityWindowWriter {
            writer: ctx.writer,
            identity,
        };
        let (report, begins) = slat_domain::apply_settled_targets_with_transitions(
            &targets,
            &self.config,
            facts,
            &reader,
            &translated_writer,
            ctx.diagnostics,
            ctx.standins,
            &mut self.memory,
            ctx.presentation,
            ctx.now,
        );

        let written_frames: Vec<(LogicalWindowId, Rect)> = report
            .window_results
            .iter()
            .filter_map(|result| match result.status {
                LayoutWindowStatus::Written(_) => Some((result.window_id, result.transition.to)),
                _ => None,
            })
            .collect();
        if report.unreadable_windows.is_empty() {
            self.last_targets = next_map;
        }

        EffectExecutionSummary {
            skipped_unchanged: false,
            unsupported_effects,
            deferred_effects: 0,
            report: Some(report),
            begins,
            written_frames,
        }
    }
}

fn resolve_surface(identity: &WindowIdentityRegistry, logical_as_surface: WindowId) -> WindowId {
    let logical = LogicalWindowId(u64::from(logical_as_surface.0));
    identity
        .active_surface(logical)
        .unwrap_or(logical_as_surface)
}

/// Adapts `WindowReading` from `LogicalWindowId` (mapped via transitional u32
/// surface ids inside `slat-domain`) to the registry's active `SurfaceId`.
struct IdentityWindowReader<'a> {
    desktop: &'a dyn WindowReading,
    identity: &'a WindowIdentityRegistry,
}

impl WindowReading for IdentityWindowReader<'_> {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<slat_domain::Window>, ReadError> {
        self.desktop.windows(filter, display)
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        self.desktop
            .live_window(resolve_surface(self.identity, window_id))
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        self.desktop
            .size_limits(resolve_surface(self.identity, window_id))
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        self.desktop.focused_window()
    }

    fn window_ids_at(&self, point: Point) -> Result<Vec<WindowId>, ReadError> {
        self.desktop.window_ids_at(point)
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.desktop
            .window_server_frame(resolve_surface(self.identity, window_id))
    }
}

/// Translates `WindowWriting` targets through [`WindowIdentityRegistry`] so the
/// underlying OS/scripted writer receives the active `SurfaceId`.
struct IdentityWindowWriter<'a> {
    writer: &'a dyn WindowWriting,
    identity: &'a WindowIdentityRegistry,
}

impl WindowWriting for IdentityWindowWriter<'_> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        self.writer
            .write(resolve_surface(self.identity, window_id), intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.writer.raise(resolve_surface(self.identity, window_id))
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.writer
            .activate(resolve_surface(self.identity, window_id))
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.writer
            .minimize(resolve_surface(self.identity, window_id))
    }
}
