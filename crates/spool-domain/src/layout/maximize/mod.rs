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
use super::transitions::{
    FrameTransition, TransitionKind, cover_transition, park_at_for_effect, report_park_refused,
    write_park,
};
use crate::{
    DiagnosticsReporting, LayoutConfig, LogicalWindowId, Rect, StandInPresenter, WindowReading,
    WindowWriting, ids::legacy_logical_to_surface,
};
use std::collections::BTreeMap;

pub use exit_placements::{MaximizeExitPlacement, apply_maximize_exit_placements};
pub use geometry::{
    constrained_maximize_target_rect, maximize_target_rect, maximized_border_rect,
    push_out_rect_for_sibling,
};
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

/// The target cover already presented in Phase 1, waiting for every sibling
/// park in Phase 2 before its own park write.
struct PendingTargetPark {
    face: Rect,
    park_at: Rect,
    effect: LayoutEffect,
    transition: FrameTransition,
    reason: LayoutWindowReason,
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
        config.space_padding,
        config.container_padding,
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
    let animation_enabled = crate::is_layout_animation_enabled(config);
    let target_origin_for_push = if animation_enabled {
        cover_visible_frame(memory.last_applied.get(&target).copied(), target, standins)
            .or_else(|| {
                target_previous_effect_frame
                    .filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds]))
            })
            .or_else(|| {
                desktop
                    .live_window(legacy_logical_to_surface(target))
                    .ok()
                    .flatten()
                    .and_then(|live| live.frame)
                    .filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds]))
            })
            .unwrap_or(target_rect)
    } else {
        target_rect
    };
    let mut pending_target_park: Option<PendingTargetPark> = None;
    let mut pending_target_flight: Option<(Rect, Rect)> = None;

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

        // Item #196 ticket 03: every visible discrete change, including the
        // Maximize target, is carried by a stand-in flight. A real target
        // presents a Transition cover and parks first; a target already
        // behind a resident cover keeps that cover. The real window is written
        // once at the flight endpoint (`Unpark`).
        if window_id == target
            && !already_applied
            && animation_enabled
            && crate::frame_is_visible(effect.frame(), &[screen_bounds])
        {
            let reason = if last_applied.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            };
            let transition = FrameTransition::instant(live_frame, effect.frame());
            // Item #196: the live frame is the target's on-screen truth even
            // when Layout Memory is empty or holds a stale cover/park.
            let target_live_frame = match desktop.live_window(legacy_logical_to_surface(target)) {
                Ok(Some(live)) => live.frame,
                Ok(None) => None,
                Err(error) => {
                    report_error(
                        diagnostics,
                        "window facts unreadable",
                        target,
                        error.to_string(),
                        None,
                        &mut report,
                    );
                    report.unreadable_windows.push(target);
                    None
                }
            };
            let cover_frame = cover_visible_frame(last_applied, target, standins);
            let real_face = match last_applied {
                Some(LayoutEffect::PlaceRealWindow(frame))
                    if crate::frame_is_visible(frame, &[screen_bounds]) =>
                {
                    Some(frame)
                }
                _ => target_live_frame
                    .filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds])),
            };
            let target_really_on_screen = target_live_frame
                .is_some_and(|frame| crate::frame_is_visible(frame, &[screen_bounds]));
            let park_face = if target_had_cover {
                match cover_frame {
                    Some(face) if !target_really_on_screen => {
                        memory.clear_mismatch(target);
                        memory.record_applied(target, effect);
                        memory.record_live_frame(target, effect.frame());
                        pending_target_flight = Some((face, effect.frame()));
                        report.window_results.push(LayoutWindowReport {
                            window_id: target,
                            transition,
                            status: LayoutWindowStatus::Written(reason),
                        });
                        continue;
                    }
                    Some(face) => Some(face),
                    None => real_face,
                }
            } else {
                cover_frame.or(real_face)
            };
            if let Some(face) = park_face {
                cover_transition(target, face, effect.frame(), standins);
                let park_at =
                    park_at_for_effect(effect, face.size, screen_bounds, config.offscreen_corner);
                pending_target_park = Some(PendingTargetPark {
                    face,
                    park_at,
                    effect,
                    transition,
                    reason,
                });
                continue;
            }
        }

        // A covered target with animation disabled (or no readable cover
        // face) restores through the ordinary instant write; the cover is
        // retained for one frame and settled from live facts by the loop.
        if window_id == target && target_had_cover && !already_applied {
            let reason = if last_applied.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            };
            let transition = FrameTransition::instant(live_frame, effect.frame());
            report.writes += 1;
            report.written_windows.push(target);
            let note = WriteNote::whole_frame(None, TransitionKind::Instant);
            let unpark = last_applied
                .is_some_and(LayoutEffect::parks_real_window)
                .then(|| super::effect::unpark_arm(effect, screen_bounds, config.offscreen_corner))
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
                None => write_effect(target, effect, note, writer, diagnostics, &mut report),
            };
            let status = match result {
                Ok(()) => {
                    report.accepted_windows.push(target);
                    memory.clear_mismatch(target);
                    memory.record_applied(target, effect);
                    memory.record_live_frame(target, effect.frame());
                    report_standin_dismissal(&mut report, target);
                    LayoutWindowStatus::Written(reason)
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

        // Push-out animation for visible siblings (tiled brothers & ordinary
        // floating windows): cover at their current on-screen frame, park the
        // real window offscreen, and fly the cover offscreen along the
        // relative direction from the expanding target window. Once offscreen,
        // `FlightIntent::DismissParked` dismisses the cover while keeping the
        // real window parked.
        if window_id != target
            && !already_applied
            && animation_enabled
            && matches!(effect, LayoutEffect::ParkedRealWindow { .. })
        {
            let sibling_face =
                cover_visible_frame(last_applied, window_id, standins).or_else(|| {
                    live_frame.filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds]))
                });
            if let Some(face) = sibling_face {
                let push_out = push_out_rect_for_sibling(
                    target_origin_for_push,
                    target_rect,
                    screen_bounds,
                    face,
                );
                cover_transition(window_id, face, face, standins);
                let park_at = effect.frame();
                report.writes += 1;
                report.written_windows.push(window_id);
                match write_park(window_id, park_at, writer) {
                    Ok(()) => {
                        report.accepted_windows.push(window_id);
                        memory.clear_mismatch(window_id);
                        memory.record_applied(window_id, effect);
                        memory.record_live_frame(window_id, park_at);
                        report.standin_cover_flights.push(StandInCoverFlight {
                            window_id,
                            from: face,
                            to: push_out,
                            intent: crate::FlightIntent::DismissParked,
                        });
                        report.window_results.push(LayoutWindowReport {
                            window_id,
                            transition: FrameTransition::instant(live_frame, park_at),
                            status: LayoutWindowStatus::Written(if last_applied.is_some() {
                                LayoutWindowReason::TargetChanged
                            } else {
                                LayoutWindowReason::InitialTarget
                            }),
                        });
                    }
                    Err(error) => {
                        standins.dismiss(window_id);
                        report_park_refused(window_id, &error, diagnostics, &mut report);
                        report.window_results.push(LayoutWindowReport {
                            window_id,
                            transition: FrameTransition::instant(live_frame, park_at),
                            status: LayoutWindowStatus::Rejected {
                                reason: LayoutWindowReason::WriteRefused,
                                error: error.to_string(),
                            },
                        });
                    }
                }
                continue;
            }
        }

        let in_place_now = in_place(effect, live_frame);

        if in_place_now {
            if !already_applied {
                prepare_effect(window_id, effect, standins);
                finish_effect(
                    window_id,
                    effect,
                    standins,
                    config.standin_fade_out_duration_ms,
                );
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
                config.standin_fade_out_duration_ms,
            ),
            None => apply_effect(
                window_id,
                note,
                effect,
                writer,
                diagnostics,
                standins,
                &mut report,
                config.standin_fade_out_duration_ms,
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
            if window_id == target && target_had_cover {
                report_standin_dismissal(&mut report, target);
            }
        }
    }

    if let Some(pending) = pending_target_park {
        report.writes += 1;
        report.written_windows.push(target);
        match write_park(target, pending.park_at, writer) {
            Ok(()) => {
                report.accepted_windows.push(target);
                memory.clear_mismatch(target);
                memory.record_applied(target, pending.effect);
                memory.record_live_frame(target, pending.effect.frame());
                report.standin_cover_flights.push(StandInCoverFlight {
                    window_id: target,
                    from: pending.face,
                    to: pending.effect.frame(),
                    intent: crate::FlightIntent::Land,
                });
                report.window_results.push(LayoutWindowReport {
                    window_id: target,
                    transition: pending.transition,
                    status: LayoutWindowStatus::Written(pending.reason),
                });
            }
            Err(error) => {
                report_park_refused(target, &error, diagnostics, &mut report);
                report.window_results.push(LayoutWindowReport {
                    window_id: target,
                    transition: pending.transition,
                    status: LayoutWindowStatus::Rejected {
                        reason: LayoutWindowReason::WriteRefused,
                        error: error.to_string(),
                    },
                });
            }
        }
    }
    if let Some((from, to)) = pending_target_flight {
        report.standin_cover_flights.push(StandInCoverFlight {
            window_id: target,
            from,
            to,
            intent: crate::FlightIntent::Land,
        });
    }
    report
}
