mod geometry;

use super::containment::{WindowTileState, calculate_offscreen_rect};
use super::effect::{
    LayoutEffect, WriteNote, apply_effect, finish_effect, prepare_effect, write_effect,
};
use super::reconcile::{
    LayoutMemory, MismatchOutcome, MismatchReport, handle_mismatch, in_place, report_error,
    report_standin_dismissal,
};
use super::report::{LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus};
use super::transitions::{FrameTransition, TransitionKind};
use crate::WindowLimits;
use crate::{
    DiagnosticsReporting, FrameAnimationSpec, LayoutConfig, Rect, StandInPresenter, WindowId,
    WindowReading, WindowWriting,
};
use std::collections::BTreeMap;

pub use geometry::{constrained_maximize_target_rect, maximize_target_rect};

/// One window's restored presentation for a Maximize exit.
///
/// The caller derives it from engine truth alone: the Window Chain geometry and
/// the constraints Layout Memory already recorded during a readable pass. That
/// keeps the exit from waiting for a fresh Accessibility generation, which the
/// Maximize writes themselves just invalidated.
#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeExitPlacement {
    pub window_id: WindowId,
    pub state: WindowTileState,
}

impl MaximizeExitPlacement {
    /// The frame this placement parks the real window at, or places it at.
    pub fn frame(&self) -> Rect {
        self.state.target_frame()
    }

    /// Whether the real window is meant to be visible after this placement.
    /// A `SnapshotProxy` parks it offscreen behind a stand-in instead.
    pub fn is_visible_placement(&self) -> bool {
        matches!(
            self.state,
            WindowTileState::Normal { .. } | WindowTileState::Centered { .. }
        )
    }
}

/// The transition one Maximize write may carry.
///
/// Maximize is a transient geometry change, not a structural one: the target
/// leaves and rejoins the visible frame, while its neighbours park and unpark.
/// Only the target may keep the application's own tween, and only when the
/// user's configuration allows animation (ADR-0044 §5), the whole move happens
/// inside one display, and the target fits the size limits Layout Memory
/// recorded — the frame conditions `NativeAnim::decide_for_pass` applies to a
/// settled direct write. Maximize reaches this policy directly instead of
/// through `NativeAnim` because it never runs a settled pass, and it always
/// originates from a command, so no `PassOrigin` gate applies. A park, a proxy,
/// a non-target window, an off-screen leg, or a disabled switch stays `Instant`
/// so the historical no-flash contract holds (ADR-0041 decision 5).
fn maximize_transition(
    config: &LayoutConfig,
    memory: &LayoutMemory,
    window_id: WindowId,
    from: Option<Rect>,
    to: Rect,
    screen_bounds: Rect,
    on_screen_leg: bool,
) -> FrameTransition {
    // The one config interpreter (see `FrameAnimationSpec::from_layout_config`):
    // Maximize asks the same question the engine's presentation choice asks,
    // so "animation off" cannot mean two different things.
    let animation_enabled =
        config.window_frame_animation && FrameAnimationSpec::from_layout_config(config).is_some();
    // A remembered leg is not proof the window is still there: the user may
    // have moved it since the last pass. The live frame Layout Memory recorded
    // is the newer fact, so it must be on screen too.
    let remembered_live_on_screen = memory
        .window_facts(window_id)
        .and_then(|facts| facts.live_frame)
        .is_none_or(|frame| crate::frame_is_visible(frame, &[screen_bounds]));
    let within_screen = from.is_some_and(|frame| crate::frame_is_visible(frame, &[screen_bounds]))
        && crate::frame_is_visible(to, &[screen_bounds])
        && remembered_live_on_screen;
    let fits = crate::accommodates(
        memory
            .known_limits(window_id)
            .unwrap_or_else(WindowLimits::unconstrained),
        to,
    );
    if on_screen_leg && animation_enabled && within_screen && fits {
        FrameTransition {
            from,
            to,
            kind: TransitionKind::Animated,
        }
    } else {
        FrameTransition::instant(from, to)
    }
}

/// Apply a Maximize exit plan through the settled prepare/write/finish path
/// without reading live Accessibility facts.
///
/// Accepted writes are recorded in Layout Memory so the next reconcile sees the
/// restored presentation. A refused write leaves the previous park effect in
/// place, which is what makes the next dirty reconcile retry it.
pub fn apply_maximize_exit_placements(
    target: WindowId,
    placements: &[MaximizeExitPlacement],
    screen_bounds: Rect,
    config: &LayoutConfig,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let mut report = LayoutPassReport::default();
    for placement in placements {
        let window_id = placement.window_id;
        let effect = LayoutEffect::from_state(&placement.state);
        let from = memory
            .last_applied
            .get(&window_id)
            .map(|effect| effect.frame());
        let transition = maximize_transition(
            config,
            memory,
            window_id,
            from,
            effect.frame(),
            screen_bounds,
            // Only the Maximize target tweens: a neighbour is restored from
            // its offscreen park, and unparking it across the display edge is
            // exactly the flash the instant park contract prevents.
            matches!(effect, LayoutEffect::PlaceRealWindow(_)) && window_id == target,
        );
        report.writes += 1;
        report.written_windows.push(window_id);
        let result = apply_effect(
            window_id,
            WriteNote::whole_frame(None, transition.kind),
            effect,
            writer,
            diagnostics,
            standins,
            &mut report,
        );
        let status = match result {
            Ok(()) => {
                report.accepted_windows.push(window_id);
                memory.record_applied(window_id, effect);
                LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
            }
            Err(error) => LayoutWindowStatus::Rejected {
                reason: LayoutWindowReason::WriteRefused,
                error: error.to_string(),
            },
        };
        report.window_results.push(LayoutWindowReport {
            window_id,
            transition,
            status,
        });
    }
    report
}

/// The window facts and ports for one transient Maximize pass.
pub struct MaximizeLayoutContext<'a> {
    pub window_ids: &'a [WindowId],
    pub target: WindowId,
    /// Whether the Maximize record says a stand-in was covering the target
    /// when the mode began (`MaximizeState::target_was_proxy`).
    pub target_was_proxy: bool,
    pub screen_bounds: Rect,
    pub config: &'a LayoutConfig,
    pub desktop: &'a dyn WindowReading,
    pub writer: &'a dyn WindowWriting,
    pub diagnostics: &'a dyn DiagnosticsReporting,
    /// Frames of newly parked windows, captured before their first offscreen
    /// write so exit can restore them. Existing entries are left alone to keep
    /// dirty retries idempotent.
    pub parked_return_frames: &'a mut BTreeMap<WindowId, Rect>,
}

/// Apply a transient Maximize pass. The target alone owns the visible frame
/// inset by the ring; every other managed window is parked at the configured
/// offscreen corner without a stand-in. The caller supplies the ids from the
/// same Known Space and the return-frame map that survives until Maximize
/// exits.
pub fn apply_maximize_layout(
    context: MaximizeLayoutContext<'_>,
    memory: &mut LayoutMemory,
    standins: &mut dyn StandInPresenter,
) -> LayoutPassReport {
    let MaximizeLayoutContext {
        window_ids,
        target,
        target_was_proxy: record_was_proxy,
        screen_bounds,
        config,
        desktop,
        writer,
        diagnostics,
        parked_return_frames,
    } = context;
    let mut report = LayoutPassReport::default();
    let mut effects = Vec::with_capacity(window_ids.len());
    let mut live_frames = BTreeMap::new();

    for window_id in window_ids.iter().filter(|window_id| **window_id != target) {
        let live = match desktop.live_window(*window_id) {
            Ok(Some(live)) => live,
            Ok(None) => {
                report.window_results.push(LayoutWindowReport {
                    window_id: *window_id,
                    transition: FrameTransition::instant(None, screen_bounds),
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable),
                });
                report.skipped += 1;
                continue;
            }
            Err(error) => {
                report_error(
                    diagnostics,
                    "window facts unreadable",
                    *window_id,
                    error.to_string(),
                    None,
                    &mut report,
                );
                report.unreadable_windows.push(*window_id);
                continue;
            }
        };
        if crate::maximize_window_disposition(&live)
            == crate::MaximizeWindowDisposition::LeaveVisible
        {
            report.window_results.push(LayoutWindowReport {
                window_id: *window_id,
                transition: FrameTransition::instant(None, live.frame.unwrap_or(screen_bounds)),
                status: LayoutWindowStatus::Skipped(
                    LayoutWindowReason::MaximizeWindowPassedThrough,
                ),
            });
            report.skipped += 1;
            continue;
        }
        if let Some(frame) = live.frame {
            parked_return_frames.entry(*window_id).or_insert(frame);
        }
        live_frames.insert(*window_id, live.frame);
        let size = live
            .frame
            .map(|frame| frame.size)
            .unwrap_or(screen_bounds.size);
        let offscreen_rect = calculate_offscreen_rect(size, screen_bounds, config.offscreen_corner);
        effects.push((
            *window_id,
            LayoutEffect::ParkedRealWindow { offscreen_rect },
        ));
    }
    let target_previous_effect_frame = memory
        .last_applied
        .get(&target)
        .map(|effect| effect.frame());
    // The target leaves the ring uncovered so the Underlay's `maximized`
    // border is visible below it. `screen_bounds` still owns parking, the
    // visibility check and the returned frames.
    let target_rect = geometry::target_rect_for(
        target,
        screen_bounds,
        config.space_padding.largest_inset(),
        desktop,
        diagnostics,
        memory,
        &mut report,
    );
    effects.insert(0, (target, LayoutEffect::PlaceRealWindow(target_rect)));

    // A target the mode began behind a cover is restored rather than
    // re-covered. The Maximize record is the entry truth; Layout Memory is the
    // retry truth, so a pass after the record was written still restores a
    // target it finds proxied. A target parked with no cover needs nothing
    // special: the ordinary placement already unparks it.
    let target_had_cover = record_was_proxy || memory.has_standin_proxy(target);

    for (window_id, effect) in effects {
        let live_frame = if window_id == target {
            target_previous_effect_frame
        } else {
            live_frames.get(&window_id).copied().flatten()
        };
        let last_applied = memory.last_applied.get(&window_id).copied();
        let transition = maximize_transition(
            config,
            memory,
            window_id,
            live_frame,
            effect.frame(),
            screen_bounds,
            matches!(effect, LayoutEffect::PlaceRealWindow(_)),
        );
        let already_applied = last_applied == Some(effect);

        // ADR-0023 Amendment §3: a target the entry found behind a stand-in is
        // restored before it is enlarged. The real window is raised over its
        // cover and written to the Maximize frame here; the cover lands from
        // the engine loop's live-fact check, never from a Maximize pass that an
        // unreadable AX snapshot could delay. The record's flag lives for the
        // whole mode, so the restore runs only while the target still is not
        // the remembered placement; afterwards the ordinary in-place branch
        // reports it settled instead of re-writing an unmoved window.
        if window_id == target && target_had_cover && !already_applied {
            standins.reveal_real(target);
            prepare_effect(target, effect, standins);
            report.writes += 1;
            report.written_windows.push(target);
            let result = write_effect(
                target,
                effect,
                WriteNote::whole_frame(None, transition.kind),
                writer,
                diagnostics,
                &mut report,
            );
            match result {
                Ok(()) => {
                    report.accepted_windows.push(target);
                    memory.record_applied(target, effect);
                    memory.record_live_frame(target, effect.frame());
                    report_standin_dismissal(&mut report, target);
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: LayoutWindowStatus::Written(if last_applied == Some(effect) {
                            LayoutWindowReason::GeometryMismatch
                        } else if last_applied.is_some() {
                            LayoutWindowReason::TargetChanged
                        } else {
                            LayoutWindowReason::InitialTarget
                        }),
                    });
                }
                Err(error) => {
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: LayoutWindowStatus::Rejected {
                            reason: LayoutWindowReason::WriteRefused,
                            error: error.to_string(),
                        },
                    });
                }
            }
            continue;
        }

        let in_place_now = in_place(effect, live_frame);

        if in_place_now {
            if !already_applied {
                prepare_effect(window_id, effect, standins);
                finish_effect(window_id, effect, standins);
            }
            memory.clear_mismatch(window_id);
            memory.reaffirm_applied(window_id, effect);
            report.skipped += 1;
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
            });
            continue;
        }

        let reason = if already_applied {
            match handle_mismatch(
                memory,
                window_id,
                effect,
                live_frame,
                MismatchReport {
                    diagnostics,
                    limits: None,
                    transition,
                },
                &mut report,
            ) {
                MismatchOutcome::Retry(reason) => reason,
                MismatchOutcome::Clamped => continue,
            }
        } else {
            memory.clear_mismatch(window_id);
            if last_applied.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            }
        };

        report.writes += 1;
        report.written_windows.push(window_id);
        let result = apply_effect(
            window_id,
            WriteNote::whole_frame(None, transition.kind),
            effect,
            writer,
            diagnostics,
            standins,
            &mut report,
        );
        let accepted = result.is_ok();
        report.window_results.push(LayoutWindowReport {
            window_id,
            transition,
            status: match result {
                Ok(()) => {
                    report.accepted_windows.push(window_id);
                    LayoutWindowStatus::Written(reason)
                }
                Err(error) => LayoutWindowStatus::Rejected {
                    reason: LayoutWindowReason::WriteRefused,
                    error: error.to_string(),
                },
            },
        });
        if accepted {
            memory.record_applied(window_id, effect);
            memory.record_live_frame(window_id, effect.frame());
        }
    }

    report
}
