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
    pub(crate) activated_windows: Vec<LogicalWindowId>,
    pub(crate) raised_windows: Vec<LogicalWindowId>,
    pub(crate) warped_points: Vec<Point>,
    pub(crate) released_proxies: Vec<LogicalWindowId>,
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

    /// Release a window that left tiling (e.g. toggled to floating), unparking
    /// it and retiring its resident stand-in if it was a Snapshot Proxy.
    pub(crate) fn release_from_tiling(
        &mut self,
        id: LogicalWindowId,
        screen_bounds: Rect,
        identity: &WindowIdentityRegistry,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> bool {
        let mut released_proxy = false;
        if self.memory.parks_real_window(id) {
            let release_rect = self
                .memory
                .interaction_rect(id)
                .or_else(|| self.last_targets.get(&id).copied())
                .unwrap_or(screen_bounds);
            match identity.active_surface(id) {
                Some(surface) => {
                    if let Err(error) = ctx.writer.write(surface, WriteIntent::unpark(release_rect))
                    {
                        let mut fields = BTreeMap::new();
                        fields.insert("window".into(), surface.0.to_string());
                        fields.insert("reason".into(), error.to_string());
                        ctx.diagnostics.report(DiagnosticEvent::new(
                            DiagnosticLevel::Error,
                            "semantic proxy release unpark refused",
                            fields,
                            BTreeMap::new(),
                        ));
                    }
                }
                None => {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), id.0.to_string());
                    ctx.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Notice,
                        "semantic proxy release skipped: no active surface",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
            ctx.standins.retire(id);
            released_proxy = true;
        }
        self.memory.forget(id);
        self.last_targets.remove(&id);
        released_proxy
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
        let mut focus_targets = Vec::new();
        let mut raise_targets = Vec::new();
        let mut warp_targets = Vec::new();
        let mut unsupported_effects = 0usize;
        for effect in effects {
            match effect {
                Effect::Place { id, frame } => targets.push((*id, *frame)),
                Effect::Focus { id } => focus_targets.push(*id),
                Effect::Raise { id } => raise_targets.push(*id),
                Effect::WarpPointer { point } => warp_targets.push(*point),
                other => {
                    unsupported_effects += 1;
                    let mut fields = BTreeMap::new();
                    fields.insert("effect".into(), format!("{other:?}"));
                    ctx.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Notice,
                        "semantic effect not yet handled by executor",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }

        let mut summary = EffectExecutionSummary {
            unsupported_effects,
            ..EffectExecutionSummary::default()
        };

        if !targets.is_empty() {
            let next_map: BTreeMap<LogicalWindowId, Rect> = targets.iter().copied().collect();
            let departed: Vec<LogicalWindowId> = self
                .last_targets
                .keys()
                .copied()
                .filter(|id| !next_map.contains_key(id))
                .collect();
            for departed_id in departed {
                if self.release_from_tiling(departed_id, screen_bounds, identity, ctx) {
                    summary.released_proxies.push(departed_id);
                }
            }
            let all_recorded = targets
                .iter()
                .all(|(id, _)| self.memory.applied_effect(*id).is_some());
            if next_map == self.last_targets && all_recorded {
                summary.skipped_unchanged = true;
            } else {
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

                summary.written_frames = report
                    .window_results
                    .iter()
                    .filter_map(|result| match result.status {
                        LayoutWindowStatus::Written(_) => {
                            Some((result.window_id, result.transition.to))
                        }
                        _ => None,
                    })
                    .collect();
                if report.unreadable_windows.is_empty() {
                    self.last_targets = next_map;
                }
                summary.report = Some(report);
                summary.begins = begins;
            }
        } else if focus_targets.is_empty()
            && raise_targets.is_empty()
            && warp_targets.is_empty()
            && unsupported_effects == 0
        {
            summary.skipped_unchanged = true;
        }

        for id in focus_targets {
            let Some(surface) = identity.active_surface(id) else {
                report_missing_surface(ctx.diagnostics, "focus", id);
                continue;
            };
            match ctx.writer.activate(surface) {
                Ok(()) => summary.activated_windows.push(id),
                Err(error) => {
                    report_window_effect_error(
                        ctx.diagnostics,
                        "semantic focus activation refused",
                        surface,
                        &error,
                    );
                }
            }
        }

        for id in raise_targets {
            let Some(surface) = identity.active_surface(id) else {
                report_missing_surface(ctx.diagnostics, "raise", id);
                continue;
            };
            match ctx.writer.raise(surface) {
                Ok(()) => summary.raised_windows.push(id),
                Err(error) => {
                    report_window_effect_error(
                        ctx.diagnostics,
                        "semantic window raise refused",
                        surface,
                        &error,
                    );
                }
            }
        }

        for point in warp_targets {
            match ctx.pointer {
                Some(pointer) => match pointer.warp_pointer(point) {
                    Ok(()) => summary.warped_points.push(point),
                    Err(error) => {
                        let mut fields = BTreeMap::new();
                        fields.insert("reason".into(), error.to_string());
                        ctx.diagnostics.report(DiagnosticEvent::new(
                            DiagnosticLevel::Error,
                            "semantic pointer warp refused",
                            fields,
                            BTreeMap::new(),
                        ));
                    }
                },
                None => {
                    ctx.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Notice,
                        "semantic pointer warp skipped: no pointer writer",
                        BTreeMap::new(),
                        BTreeMap::new(),
                    ));
                }
            }
        }

        summary
    }
}

fn report_missing_surface(
    diagnostics: &dyn slat_domain::DiagnosticsReporting,
    action: &str,
    id: LogicalWindowId,
) {
    let mut fields = BTreeMap::new();
    fields.insert("action".into(), action.into());
    fields.insert("window".into(), id.0.to_string());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Notice,
        "semantic effect skipped: no active surface",
        fields,
        BTreeMap::new(),
    ));
}

fn report_window_effect_error(
    diagnostics: &dyn slat_domain::DiagnosticsReporting,
    message: &str,
    surface: WindowId,
    error: &WindowWriteError,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), surface.0.to_string());
    fields.insert("reason".into(), error.to_string());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        BTreeMap::new(),
    ));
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
