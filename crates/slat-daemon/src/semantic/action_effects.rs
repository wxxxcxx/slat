//! Window/application action effect execution (`Close`, `QuitApp`, `Minimize`,
//! `Fullscreen`, `Notify`) and Toggle-off full original-frame restoration below
//! the semantic core boundary.
//!
//! All macOS fallback chains (attribute write -> `control_state` confirmation
//! -> title-bar button press), reveal-first unparking, and pre-tiling frame
//! restoration live strictly here; `slat-core` never sees retries or port
//! mechanics.

use super::executor::{report_missing_surface, report_window_effect_error};
use super::{EffectExecutionSummary, PlatformEffectExecutor, SemanticExecutionContext};
use crate::identity::WindowIdentityRegistry;
use slat_core::{LogicalWindowId, Notification, ProcessId, Rect};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, SurfaceId, WindowControlState, WindowWriteError, WriteIntent,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct ActionEffectBatch {
    pub(super) close: Vec<LogicalWindowId>,
    pub(super) quit_app: Vec<ProcessId>,
    pub(super) minimize: Vec<LogicalWindowId>,
    pub(super) fullscreen: Vec<(LogicalWindowId, bool)>,
    pub(super) notifications: Vec<Notification>,
}

impl ActionEffectBatch {
    pub(super) fn is_empty(&self) -> bool {
        self.close.is_empty()
            && self.quit_app.is_empty()
            && self.minimize.is_empty()
            && self.fullscreen.is_empty()
            && self.notifications.is_empty()
    }
}

enum ControlFallbackOutcome {
    PrimaryOrAlreadySettled,
    ButtonFallbackSucceeded,
    Failed,
}

impl PlatformEffectExecutor {
    pub(crate) fn record_original_frame_if_absent(&mut self, id: LogicalWindowId, frame: Rect) {
        self.original_frames.entry(id).or_insert(frame);
    }

    /// Restore every managed window to its pre-tiling original frame and
    /// release any parked Snapshot Proxy or hidden Maximize windows on
    /// Toggle-off.
    pub(crate) fn restore_all_on_toggle_off(
        &mut self,
        screen_bounds: Rect,
        identity: &WindowIdentityRegistry,
        ctx: &mut SemanticExecutionContext<'_>,
        summary: &mut EffectExecutionSummary,
    ) {
        let mut ids = BTreeSet::new();
        ids.extend(self.original_frames.keys().copied());
        ids.extend(self.last_targets.keys().copied());
        ids.extend(self.hidden_return_frames.keys().copied());

        for id in ids {
            let Some(surface) = identity.active_surface(id) else {
                report_missing_surface(ctx.diagnostics, "toggleOffRestore", id);
                self.memory.forget(id);
                self.last_targets.remove(&id);
                self.hidden_return_frames.remove(&id);
                continue;
            };
            let was_proxy = self.memory.parks_real_window(id);
            let was_hidden = self.hidden_return_frames.remove(&id).is_some();
            let target_frame = self
                .original_frames
                .get(&id)
                .copied()
                .or_else(|| self.memory.interaction_rect(id))
                .or_else(|| self.last_targets.get(&id).copied())
                .unwrap_or(screen_bounds);
            let intent = if was_proxy || was_hidden {
                WriteIntent::unpark(target_frame)
            } else {
                WriteIntent::place(target_frame, false)
            };
            match ctx.writer.write(surface, intent) {
                Ok(()) => {
                    summary.restored_windows.push((id, target_frame));
                    if was_hidden {
                        summary.unhidden_windows.push(id);
                    }
                }
                Err(error) => {
                    report_window_effect_error(
                        ctx.diagnostics,
                        "semantic toggle-off restore refused",
                        surface,
                        &error,
                    );
                }
            }
            if was_proxy {
                ctx.standins.retire(id);
                summary.released_proxies.push(id);
            } else if was_hidden {
                ctx.standins.dismiss(id);
            }
            self.memory.forget(id);
            self.last_targets.remove(&id);
            self.hidden_return_frames.remove(&id);
        }
    }

    pub(super) fn reveal_before_action(
        &mut self,
        id: LogicalWindowId,
        surface: SurfaceId,
        screen_bounds: Rect,
        ctx: &mut SemanticExecutionContext<'_>,
        summary: &mut EffectExecutionSummary,
    ) -> bool {
        let is_proxy = self.memory.parks_real_window(id);
        let hidden_frame = self.hidden_return_frames.remove(&id);
        if !is_proxy && hidden_frame.is_none() {
            return true;
        }
        let target = hidden_frame
            .or_else(|| self.memory.interaction_rect(id))
            .or_else(|| self.last_targets.get(&id).copied())
            .or_else(|| self.original_frames.get(&id).copied())
            .unwrap_or(screen_bounds);
        if let Err(error) = ctx.writer.write(surface, WriteIntent::unpark(target)) {
            report_window_effect_error(
                ctx.diagnostics,
                "semantic action reveal unpark refused",
                surface,
                &error,
            );
            return false;
        }
        if is_proxy {
            ctx.standins.retire(id);
            summary.released_proxies.push(id);
        } else {
            ctx.standins.dismiss(id);
            summary.unhidden_windows.push(id);
        }
        self.memory.forget(id);
        self.last_targets.remove(&id);
        if let Err(error) = ctx.writer.activate(surface) {
            report_window_effect_error(
                ctx.diagnostics,
                "semantic action reveal activate refused",
                surface,
                &error,
            );
            return false;
        }
        true
    }
}

pub(super) fn execute_action_effects(
    executor: &mut PlatformEffectExecutor,
    batch: ActionEffectBatch,
    screen_bounds: Rect,
    identity: &WindowIdentityRegistry,
    ctx: &mut SemanticExecutionContext<'_>,
    summary: &mut EffectExecutionSummary,
) {
    summary.notifications.extend(batch.notifications);

    for id in batch.close {
        let Some(surface) = identity.active_surface(id) else {
            report_missing_surface(ctx.diagnostics, "close", id);
            continue;
        };
        if !executor.reveal_before_action(id, surface, screen_bounds, ctx, summary) {
            summary
                .notifications
                .push(Notification::warning("Cannot close window"));
            continue;
        }
        match ctx.writer.close(surface) {
            Ok(()) => summary.closed_windows.push(id),
            Err(error) => {
                report_window_effect_error(
                    ctx.diagnostics,
                    "semantic close window refused",
                    surface,
                    &error,
                );
                summary
                    .notifications
                    .push(Notification::warning("Cannot close window"));
            }
        }
    }

    for pid in batch.quit_app {
        match ctx.writer.terminate_application(pid.0) {
            Ok(()) => summary.terminated_apps.push(pid),
            Err(error) => {
                let mut fields = BTreeMap::new();
                fields.insert("pid".into(), pid.0.to_string());
                fields.insert("reason".into(), error.to_string());
                ctx.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "semantic quit application refused",
                    fields,
                    BTreeMap::new(),
                ));
                summary
                    .notifications
                    .push(Notification::warning("Cannot quit app"));
            }
        }
    }

    for id in batch.minimize {
        let Some(surface) = identity.active_surface(id) else {
            report_missing_surface(ctx.diagnostics, "minimize", id);
            continue;
        };
        if !executor.reveal_before_action(id, surface, screen_bounds, ctx, summary) {
            continue;
        }
        let outcome = run_control_fallback(
            "minimize",
            surface,
            ctx,
            |writer| writer.minimize(surface),
            |state| state.is_minimized,
            |writer| writer.press_minimize_button(surface),
        );
        match outcome {
            ControlFallbackOutcome::PrimaryOrAlreadySettled => summary.minimized_windows.push(id),
            ControlFallbackOutcome::ButtonFallbackSucceeded => {
                summary.minimized_windows.push(id);
                summary.fallback_button_presses.push(id);
            }
            ControlFallbackOutcome::Failed => {}
        }
    }

    for (id, enter) in batch.fullscreen {
        let Some(surface) = identity.active_surface(id) else {
            report_missing_surface(ctx.diagnostics, "fullscreen", id);
            continue;
        };
        if enter && !executor.reveal_before_action(id, surface, screen_bounds, ctx, summary) {
            summary
                .notifications
                .push(Notification::warning("Window does not support fullscreen"));
            continue;
        }
        let outcome = run_control_fallback(
            "fullscreen",
            surface,
            ctx,
            |writer| {
                if enter {
                    writer.enter_fullscreen(surface)
                } else {
                    writer.exit_fullscreen(surface)
                }
            },
            |state| state.is_full_screen == enter,
            |writer| writer.press_fullscreen_button(surface),
        );
        match outcome {
            ControlFallbackOutcome::PrimaryOrAlreadySettled => {
                summary.fullscreen_transitions.push((id, enter));
            }
            ControlFallbackOutcome::ButtonFallbackSucceeded => {
                summary.fullscreen_transitions.push((id, enter));
                summary.fallback_button_presses.push(id);
            }
            ControlFallbackOutcome::Failed => {
                summary
                    .notifications
                    .push(Notification::warning("Window does not support fullscreen"));
            }
        }
    }
}

fn run_control_fallback(
    action: &str,
    surface: SurfaceId,
    ctx: &SemanticExecutionContext<'_>,
    primary: impl FnOnce(&dyn slat_platform_api::legacy::WindowWriting) -> Result<(), WindowWriteError>,
    already_settled: impl FnOnce(WindowControlState) -> bool,
    button_fallback: impl FnOnce(
        &dyn slat_platform_api::legacy::WindowWriting,
    ) -> Result<(), WindowWriteError>,
) -> ControlFallbackOutcome {
    if primary(ctx.writer).is_ok() {
        return ControlFallbackOutcome::PrimaryOrAlreadySettled;
    }
    match ctx.desktop.control_state(surface) {
        Ok(Some(state)) if already_settled(state) => {
            ControlFallbackOutcome::PrimaryOrAlreadySettled
        }
        Ok(Some(_)) => match button_fallback(ctx.writer) {
            Ok(()) => ControlFallbackOutcome::ButtonFallbackSucceeded,
            Err(error) => {
                report_window_effect_error(
                    ctx.diagnostics,
                    &format!("semantic {action} button fallback refused"),
                    surface,
                    &error,
                );
                ControlFallbackOutcome::Failed
            }
        },
        Ok(None) => {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), surface.0.to_string());
            ctx.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                format!("semantic {action} fallback skipped: control state unconfirmed"),
                fields,
                BTreeMap::new(),
            ));
            ControlFallbackOutcome::Failed
        }
        Err(error) => {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), surface.0.to_string());
            fields.insert("reason".into(), error.to_string());
            ctx.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Error,
                format!("semantic {action} control state unreadable"),
                fields,
                BTreeMap::new(),
            ));
            ControlFallbackOutcome::Failed
        }
    }
}
