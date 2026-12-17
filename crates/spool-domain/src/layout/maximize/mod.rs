mod exit_placements;
mod geometry;
mod transition;

use super::containment::calculate_offscreen_rect;
use super::effect::{
    LayoutEffect, WriteNote, apply_effect, apply_effect_from_park, finish_effect, prepare_effect,
    write_effect, write_effect_from_park,
};
use super::reconcile::{
    LayoutMemory, MismatchOutcome, MismatchReport, handle_mismatch, in_place, report_error,
    report_standin_dismissal,
};
use super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
    StandInCoverFlight,
};
use super::transitions::{FrameTransition, TransitionKind};
use crate::{
    DiagnosticsReporting, LayoutConfig, LogicalWindowId, Rect, StandInPresenter, WindowReading,
    WindowWriting, ids::legacy_logical_to_surface,
};
use std::collections::BTreeMap;

pub use exit_placements::{MaximizeExitPlacement, apply_maximize_exit_placements};
pub use geometry::{constrained_maximize_target_rect, maximize_target_rect};
use transition::{cover_visible_frame, maximize_transition};

/// The window facts and ports for one transient Maximize pass.
pub struct MaximizeLayoutContext<'a> {
    pub window_ids: &'a [LogicalWindowId],
    pub target: LogicalWindowId,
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
    pub parked_return_frames: &'a mut BTreeMap<LogicalWindowId, Rect>,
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
        let live = match desktop.live_window(legacy_logical_to_surface(*window_id)) {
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

        // ADR-0023 Amendment §3, ADR-0044 §1/§5, Item #167: a target the entry
        // found behind a stand-in enlarges the *cover*, not the real window
        // behind it. The cover is the visible face, so it flies from its
        // current frame to the Maximize target on the engine's frame timeline
        // (the same timeline a swap's cover flight uses); the real window
        // stays parked behind it and is written onto the target at the
        // timeline's endpoint, when the cover already occupies that frame —
        // the identity switch the park contract keeps `Instant`.
        //
        // Writing the real window here instead would expose it: the Maximize
        // target is larger than the container the cover currently occupies,
        // so the window would stick out past its cover for the whole flight.
        //
        // The record's flag lives for the whole mode, so the restore runs only
        // while the target still is not the remembered placement; afterwards
        // the ordinary in-place branch reports it settled instead of re-writing
        // an unmoved window.
        if window_id == target && target_had_cover && !already_applied {
            let reason = if last_applied.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            };
            let cover_frame = cover_visible_frame(last_applied, target, standins);
            // The cover carries the enlarge only when the Maximize policy
            // would animate this target at all: `layoutTransitionAnimation`
            // or the duration switch off means the whole entry stays instant
            // (ADR-0044 §5's "off is really off"). The remembered live frame
            // the policy reads is the parked window's offscreen rect, so the
            // visible face here is the cover's — the surface that moves.
            let animate_cover = cover_frame.is_some_and(|_face| {
                config.window_frame_animation
                    && crate::FrameAnimationSpec::from_layout_config(config).is_some()
                    && crate::frame_is_visible(effect.frame(), &[screen_bounds])
            });
            let transition = FrameTransition::instant(live_frame, effect.frame());
            let reason_status = LayoutWindowStatus::Written(reason);
            match cover_frame {
                Some(face) if animate_cover => {
                    // The endpoint write is owned by the caller (the daemon's
                    // cover flight settles it when the cover reaches `to`),
                    // so this pass records the placement as applied without
                    // writing it. Writing here would expose the window past
                    // its still-small cover for the whole flight.
                    memory.clear_mismatch(target);
                    memory.record_applied(target, effect);
                    memory.record_live_frame(target, effect.frame());
                    report.standin_cover_flights.push(StandInCoverFlight {
                        window_id: target,
                        from: face,
                        to: effect.frame(),
                        lands_real_window: true,
                    });
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: reason_status,
                    });
                    continue;
                }
                _ => {
                    // No cover at a readable frame, or the animation switch is
                    // off: the ordinary placement writes the target and the
                    // remembered dismissal drops whatever cover is up.
                    report.writes += 1;
                    report.written_windows.push(target);
                    let note = WriteNote::whole_frame(None, TransitionKind::Instant);
                    // The target was behind a cover, so its real window is
                    // parked: restore it through the unpark arm, never by
                    // resizing it at the old park origin (Item #164).
                    let unpark = last_applied
                        .is_some_and(LayoutEffect::parks_real_window)
                        .then(|| {
                            super::effect::unpark_arm(
                                effect,
                                screen_bounds,
                                config.offscreen_corner,
                            )
                        })
                        .flatten();
                    let result = match unpark {
                        Some(park_at) => write_effect_from_park(
                            target,
                            note,
                            effect,
                            park_at,
                            writer,
                            diagnostics,
                            &mut report,
                        ),
                        None => {
                            write_effect(target, effect, note, writer, diagnostics, &mut report)
                        }
                    };
                    let status = match result {
                        Ok(()) => {
                            report.accepted_windows.push(target);
                            memory.clear_mismatch(target);
                            memory.record_applied(target, effect);
                            memory.record_live_frame(target, effect.frame());
                            report_standin_dismissal(&mut report, target);
                            reason_status
                        }
                        Err(error) => LayoutWindowStatus::Rejected {
                            reason: LayoutWindowReason::WriteRefused,
                            error: error.to_string(),
                        },
                    };
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status,
                    });
                    continue;
                }
            }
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
        let note = WriteNote::whole_frame(None, transition.kind);
        // A parked neighbour is restored through the unpark arm: off the
        // visible area at the landing size, then placed (Item #164).
        let unpark = last_applied
            .is_some_and(LayoutEffect::parks_real_window)
            .then(|| super::effect::unpark_arm(effect, screen_bounds, config.offscreen_corner))
            .flatten();
        let result = match unpark {
            Some(park_at) => apply_effect_from_park(
                window_id,
                note,
                effect,
                park_at,
                writer,
                diagnostics,
                standins,
                &mut report,
            ),
            None => apply_effect(
                window_id,
                note,
                effect,
                writer,
                diagnostics,
                standins,
                &mut report,
            ),
        };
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
