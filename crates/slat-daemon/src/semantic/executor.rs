//! Platform effect executor consuming full-target `Effect::Place` declarations
//! from `slat-core::CoreMachine`, diffing against the last dispatched targets,
//! and delegating landed writes and ADR-0047 stand-in flights to
//! `slat_platform_api::legacy::apply_settled_targets_with_transitions`.

use super::SemanticExecutionContext;
use super::action_effects::{ActionEffectBatch, execute_action_effects};
use super::identity_adapters::{IdentityWindowReader, IdentityWindowWriter};
use super::space_effects::{SpaceEffectBatch, execute_space_effects};
use crate::identity::WindowIdentityRegistry;
use slat_core::{
    DisplayId, DisplaySpaces, Effect, LogicalWindowId, Notification, ProcessId, Rect, SpaceId,
};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, LayoutConfig, LayoutMemory, LayoutPassReport,
    LayoutWindowStatus, OffscreenCorner, PassFacts, PassOrigin, Point, PresentationBegin,
    SpaceVisibility, WindowId, WindowWriteError, WriteIntent,
};
use std::collections::BTreeMap;

/// Pass-level parameters supplied by [`super::SemanticTilingPipeline`] for one
/// effect execution pass.
pub(crate) struct EffectPassParams<'a> {
    pub(crate) origin: PassOrigin,
    pub(crate) space_visibility: SpaceVisibility,
    pub(crate) screen_bounds: Rect,
    pub(crate) displays: &'a [DisplaySpaces],
    pub(crate) in_flight_origin: Option<SpaceId>,
    pub(crate) identity: &'a WindowIdentityRegistry,
}

/// Summary of executing one batch of semantic [`Effect`]s.
#[derive(Debug, Default)]
pub(crate) struct EffectExecutionSummary {
    pub(crate) skipped_unchanged: bool,
    pub(crate) deferred_effects: usize,
    pub(crate) report: Option<LayoutPassReport>,
    pub(crate) begins: Vec<PresentationBegin>,
    pub(crate) written_frames: Vec<(LogicalWindowId, Rect)>,
    pub(crate) activated_windows: Vec<LogicalWindowId>,
    pub(crate) raised_windows: Vec<LogicalWindowId>,
    pub(crate) warped_points: Vec<Point>,
    pub(crate) released_proxies: Vec<LogicalWindowId>,
    pub(crate) hidden_windows: Vec<LogicalWindowId>,
    pub(crate) unhidden_windows: Vec<LogicalWindowId>,
    pub(crate) switched_spaces: Vec<(DisplayId, SpaceId)>,
    pub(crate) superseded_space_target: Option<SpaceId>,
    pub(crate) moved_to_space: Vec<(LogicalWindowId, SpaceId)>,
    pub(crate) indeterminate_space_moves: Vec<(LogicalWindowId, SpaceId)>,
    pub(crate) closed_windows: Vec<LogicalWindowId>,
    pub(crate) terminated_apps: Vec<ProcessId>,
    pub(crate) minimized_windows: Vec<LogicalWindowId>,
    pub(crate) fullscreen_transitions: Vec<(LogicalWindowId, bool)>,
    pub(crate) fallback_button_presses: Vec<LogicalWindowId>,
    pub(crate) restored_windows: Vec<(LogicalWindowId, Rect)>,
    pub(crate) notifications: Vec<Notification>,
}

/// Executes declarative [`Effect::Place`] targets with full-target diffing,
/// `LayoutMemory` reconciliation, `WindowLimits` three-state rendering, and
/// ADR-0047 stand-in flights.
#[derive(Debug, Default)]
pub(crate) struct PlatformEffectExecutor {
    config: LayoutConfig,
    pub(super) last_targets: BTreeMap<LogicalWindowId, Rect>,
    pub(super) original_frames: BTreeMap<LogicalWindowId, Rect>,
    pub(super) hidden_return_frames: BTreeMap<LogicalWindowId, Rect>,
    pub(super) memory: LayoutMemory,
}

impl PlatformEffectExecutor {
    pub(crate) fn new(config: LayoutConfig) -> Self {
        Self {
            config,
            last_targets: BTreeMap::new(),
            original_frames: BTreeMap::new(),
            hidden_return_frames: BTreeMap::new(),
            memory: LayoutMemory::default(),
        }
    }

    pub(crate) fn forget_window(&mut self, id: LogicalWindowId) {
        self.last_targets.remove(&id);
        self.original_frames.remove(&id);
        self.hidden_return_frames.remove(&id);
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
        params: EffectPassParams<'_>,
        ctx: &mut SemanticExecutionContext<'_>,
    ) -> EffectExecutionSummary {
        let EffectPassParams {
            origin,
            space_visibility,
            screen_bounds,
            displays,
            in_flight_origin,
            identity,
        } = params;
        let mut targets = Vec::new();
        let mut hide_targets = Vec::new();
        let mut focus_targets = Vec::new();
        let mut raise_targets = Vec::new();
        let mut warp_targets = Vec::new();
        let mut space_batch = SpaceEffectBatch {
            move_to_space: Vec::new(),
            switch_space: Vec::new(),
            create_space: Vec::new(),
            destroy_space: Vec::new(),
            move_space: Vec::new(),
        };
        let mut action_batch = ActionEffectBatch {
            close: Vec::new(),
            quit_app: Vec::new(),
            minimize: Vec::new(),
            fullscreen: Vec::new(),
            notifications: Vec::new(),
        };
        for effect in effects {
            match effect {
                Effect::Place { id, frame, .. } => targets.push((*id, *frame)),
                Effect::Hide { id } => hide_targets.push(*id),
                Effect::Focus { id } => focus_targets.push(*id),
                Effect::Raise { id } => raise_targets.push(*id),
                Effect::WarpPointer { point } => warp_targets.push(*point),
                Effect::MoveToSpace { id, space } => {
                    space_batch.move_to_space.push((*id, *space));
                }
                Effect::SwitchSpace { display, target } => {
                    space_batch.switch_space.push((display.clone(), *target));
                }
                Effect::CreateSpace { display } => {
                    space_batch.create_space.push(display.clone());
                }
                Effect::DestroySpace { space } => space_batch.destroy_space.push(*space),
                Effect::MoveSpace {
                    space,
                    target_index,
                } => space_batch.move_space.push((*space, *target_index)),
                Effect::Close { id } => action_batch.close.push(*id),
                Effect::QuitApp { pid } => action_batch.quit_app.push(*pid),
                Effect::Minimize { id } => action_batch.minimize.push(*id),
                Effect::Fullscreen { id, enter } => action_batch.fullscreen.push((*id, *enter)),
                Effect::Notify(notification) => {
                    action_batch.notifications.push(notification.clone())
                }
            }
        }

        let mut summary = EffectExecutionSummary::default();

        for id in hide_targets {
            let Some(surface) = identity.active_surface(id) else {
                report_missing_surface(ctx.diagnostics, "hide", id);
                continue;
            };
            let return_frame = self
                .last_targets
                .get(&id)
                .copied()
                .or_else(|| {
                    ctx.desktop
                        .live_window(surface)
                        .ok()
                        .flatten()
                        .and_then(|live| live.frame)
                })
                .unwrap_or(screen_bounds);
            let park_frame =
                offscreen_park_frame(screen_bounds, return_frame, self.config.offscreen_corner);
            match ctx.writer.write(surface, WriteIntent::park(park_frame)) {
                Ok(()) => {
                    self.hidden_return_frames.insert(id, return_frame);
                    self.last_targets.remove(&id);
                    self.memory.forget(id);
                    ctx.standins.dismiss(id);
                    summary.hidden_windows.push(id);
                }
                Err(error) => {
                    report_window_effect_error(
                        ctx.diagnostics,
                        "semantic hide park refused",
                        surface,
                        &error,
                    );
                }
            }
        }

        if !targets.is_empty() {
            for &(id, frame) in &targets {
                if self.hidden_return_frames.remove(&id).is_some() {
                    match identity.active_surface(id) {
                        Some(surface) => {
                            if let Err(error) =
                                ctx.writer.write(surface, WriteIntent::unpark(frame))
                            {
                                report_window_effect_error(
                                    ctx.diagnostics,
                                    "semantic unhide unpark refused",
                                    surface,
                                    &error,
                                );
                            } else {
                                summary.unhidden_windows.push(id);
                            }
                        }
                        None => report_missing_surface(ctx.diagnostics, "unhide", id),
                    }
                }
            }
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
                    space_visibility,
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
                let (report, begins) =
                    slat_platform_api::legacy::apply_settled_targets_with_transitions(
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
        } else if summary.hidden_windows.is_empty()
            && focus_targets.is_empty()
            && raise_targets.is_empty()
            && warp_targets.is_empty()
            && space_batch.is_empty()
            && action_batch.is_empty()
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
            // A hidden floating window returning on Maximize exit receives
            // `Raise` without `Place`; unpark it back to its saved frame first.
            if let Some(return_frame) = self.hidden_return_frames.remove(&id) {
                match ctx.writer.write(surface, WriteIntent::unpark(return_frame)) {
                    Ok(()) => summary.unhidden_windows.push(id),
                    Err(error) => {
                        report_window_effect_error(
                            ctx.diagnostics,
                            "semantic floating unhide unpark refused",
                            surface,
                            &error,
                        );
                    }
                }
            }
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

        if !space_batch.is_empty() {
            execute_space_effects(
                space_batch,
                displays,
                in_flight_origin,
                identity,
                ctx,
                &mut summary,
            );
        }

        if !action_batch.is_empty() {
            execute_action_effects(
                self,
                action_batch,
                screen_bounds,
                identity,
                ctx,
                &mut summary,
            );
        }

        summary
    }
}

fn offscreen_park_frame(screen_bounds: Rect, reference: Rect, corner: OffscreenCorner) -> Rect {
    let width = reference.size.width.max(1.0);
    let height = reference.size.height.max(1.0);
    let x = match corner {
        OffscreenCorner::BottomLeft | OffscreenCorner::Left => {
            screen_bounds.origin.x - width - 100.0
        }
        OffscreenCorner::BottomRight | OffscreenCorner::Right => {
            screen_bounds.origin.x + screen_bounds.size.width + 100.0
        }
    };
    let y = match corner {
        OffscreenCorner::Left | OffscreenCorner::Right => reference.origin.y,
        OffscreenCorner::BottomLeft | OffscreenCorner::BottomRight => {
            screen_bounds.origin.y + screen_bounds.size.height + 100.0
        }
    };
    Rect::new(x, y, width, height)
}

pub(super) fn report_missing_surface(
    diagnostics: &dyn slat_platform_api::legacy::DiagnosticsReporting,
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

pub(super) fn report_window_effect_error(
    diagnostics: &dyn slat_platform_api::legacy::DiagnosticsReporting,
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
