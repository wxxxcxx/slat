//! The Maximize exit plan: one window's restored presentation and the pass
//! that applies it through the settled prepare/write/finish path.

use super::super::containment::WindowTileState;
use super::super::effect::{LayoutEffect, WriteNote, apply_effect, apply_effect_from_park};
use super::super::reconcile::LayoutMemory;
use super::super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
    StandInCoverFlight,
};
use super::super::transitions::{
    FrameTransition, cover_transition_parts, park_at_for_effect, report_park_refused,
    snapshot_target_for, write_park,
};
use super::maximize_transition;
use crate::{
    DiagnosticsReporting, LayoutConfig, LogicalWindowId, Rect, SnapshotTarget, StandInPresenter,
    WindowWriting,
};

/// One window's restored presentation for a Maximize exit.
///
/// The caller derives it from engine truth alone: the Window Chain geometry and
/// the constraints Layout Memory already recorded during a readable pass. That
/// keeps the exit from waiting for a fresh Accessibility generation, which the
/// Maximize writes themselves just invalidated.
#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeExitPlacement {
    pub window_id: LogicalWindowId,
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

/// Apply a Maximize exit plan through the settled prepare/write/finish path
/// without reading live Accessibility facts.
///
/// Accepted writes are recorded in Layout Memory so the next reconcile sees the
/// restored presentation. A refused write leaves the previous park effect in
/// place, which is what makes the next dirty reconcile retry it.
///
/// The target's visible motion is the cover's when it has one (Item #167):
/// this pass then hands the flight to the caller and calls no `finish_effect`
/// for it, because the cover must outlive the pass until the timeline's
/// endpoint (or, on a frame the window cannot occupy, stay as the resident
/// proxy).
#[allow(clippy::too_many_arguments)]
pub fn apply_maximize_exit_placements(
    target: LogicalWindowId,
    placements: &[MaximizeExitPlacement],
    screen_bounds: Rect,
    config: &LayoutConfig,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let mut report = LayoutPassReport::default();
    let animation_enabled = crate::is_layout_animation_enabled(config);
    let max_rect = memory
        .last_applied
        .get(&target)
        .map(|applied| applied.frame())
        .filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds]))
        .unwrap_or_else(|| {
            super::maximize_target_rect(
                screen_bounds,
                config.space_padding,
                config.container_padding,
            )
        });
    let target_slot_rect = placements
        .iter()
        .find(|placement| placement.window_id == target)
        .map(|placement| LayoutEffect::from_state(&placement.state))
        .and_then(|effect| effect.flight_target().or_else(|| Some(effect.frame())))
        .unwrap_or(max_rect);

    for placement in placements {
        let window_id = placement.window_id;
        let effect = LayoutEffect::from_state(&placement.state);
        let last_applied = memory.last_applied.get(&window_id).copied();
        let from = last_applied.map(|applied| applied.frame());
        if window_id == target
            && let Some(flight) = exit_cover_flight(
                target,
                effect,
                last_applied,
                from,
                config,
                screen_bounds,
                standins,
            )
        {
            let transition = FrameTransition::instant(from, effect.frame());
            cover_transition_parts(window_id, flight.present_at, flight.capture, standins);
            if flight.present_at.is_some() {
                let park_at = park_at_for_effect(
                    effect,
                    flight.from.size,
                    screen_bounds,
                    config.offscreen_corner,
                );
                report.writes += 1;
                report.written_windows.push(window_id);
                if let Err(error) = write_park(window_id, park_at, writer) {
                    report_park_refused(window_id, &error, diagnostics, &mut report);
                    report.window_results.push(LayoutWindowReport {
                        window_id,
                        transition,
                        status: LayoutWindowStatus::Rejected {
                            reason: LayoutWindowReason::WriteRefused,
                            error: error.to_string(),
                        },
                    });
                    continue;
                }
                report.accepted_windows.push(window_id);
            }
            memory.clear_mismatch(window_id);
            memory.record_applied(window_id, effect);
            memory.record_live_frame(window_id, effect.frame());
            report.standin_cover_flights.push(StandInCoverFlight {
                window_id,
                from: flight.from,
                to: flight.to,
                intent: if flight.lands_real_window {
                    crate::FlightIntent::Land
                } else {
                    crate::FlightIntent::Resident
                },
                opacity: None,
            });
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
                status: LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged),
            });
            continue;
        }
        // Pull-back animation for parked siblings: present a transition cover
        // at the mirror off-screen push-out origin and glide it back into the
        // sibling's restored slot simultaneously with the shrinking target.
        // The real window is already parked offscreen, so no park write is
        // needed; landing unparks (or keeps Resident if unfitting).
        if window_id != target
            && animation_enabled
            && let Some(target_face) = effect
                .flight_target()
                .filter(|rect| rects_intersect(*rect, screen_bounds))
        {
            let push_out_start = super::push_out_rect_for_sibling(
                target_slot_rect,
                max_rect,
                screen_bounds,
                target_face,
            );
            // Reuse the sibling's cached screenshot for a fitting pull-back
            // instead of registering a fresh offscreen capture per sibling
            // (avoids capture storms on Maximize exit); unfitting Resident
            // proxies still register their snapshot target.
            let capture = effect.snapshot_target();
            cover_transition_parts(window_id, Some(push_out_start), capture, standins);
            standins.set_stand_in_opacity(window_id, 0.0);
            memory.clear_mismatch(window_id);
            memory.record_applied(window_id, effect);
            memory.record_live_frame(window_id, target_face);
            let intent = match effect {
                LayoutEffect::PlaceRealWindow(_) => crate::FlightIntent::Land,
                LayoutEffect::SnapshotProxy { .. } => crate::FlightIntent::Resident,
                LayoutEffect::ParkedRealWindow { .. } => crate::FlightIntent::DismissParked,
            };
            report.standin_cover_flights.push(StandInCoverFlight {
                window_id,
                from: push_out_start,
                to: target_face,
                intent,
                opacity: Some((0.0, 1.0)),
            });
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition: FrameTransition::instant(Some(push_out_start), target_face),
                status: LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged),
            });
            continue;
        }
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
        let note = WriteNote::whole_frame(None, transition.kind);
        // A neighbour now on screen was parked by the Maximize entry. Its
        // restore is the unpark arm first — move it off the visible area at
        // the landing size, then place it — so the resize happens where the
        // user cannot see it (Item #164).
        let unpark = last_applied
            .is_some_and(LayoutEffect::parks_real_window)
            .then(|| {
                super::super::effect::unpark_arm(effect, screen_bounds, config.offscreen_corner)
            })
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

/// The cover flight a Maximize exit owes its target (Item #167).
struct ExitCoverFlight {
    /// The face to present the cover at before the flight starts, when no
    /// cover is on screen yet (the real window is).
    present_at: Option<Rect>,
    /// The capture this flight's cover needs (Item #170 H1), `None` when no
    /// stand-in is on screen to feed.
    capture: Option<SnapshotTarget>,
    /// The cover's visible origin.
    from: Rect,
    /// Where the cover ends.
    to: Rect,
    /// Whether the endpoint hands the identity to the real window.
    lands_real_window: bool,
}

/// Decide whether the exit's target owes its visible motion to a cover.
///
/// The owner's exit rule: the restored frame decides the path. A real window
/// whose restored frame can hold it flies itself (the ordinary animated
/// write); a target behind a cover, or one whose restored frame cannot hold
/// it, is presented by the cover first and the cover flies to the frame.
/// The accommodation fact is already folded into the placement's state (a
/// `SnapshotProxy` is the frame the window cannot occupy), so this reads the
/// presentation the plan resolved rather than re-deriving the predicate.
fn exit_cover_flight(
    target: LogicalWindowId,
    effect: LayoutEffect,
    last_applied: Option<LayoutEffect>,
    origin_frame: Option<Rect>,
    config: &LayoutConfig,
    screen_bounds: Rect,
    standins: &dyn StandInPresenter,
) -> Option<ExitCoverFlight> {
    if !crate::is_layout_animation_enabled(config) {
        return None;
    }
    let visible = |frame: Option<Rect>| {
        frame.filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds]))
    };
    let cover_face = visible(standins.stand_in_window_frame(target));
    let real_face = visible(origin_frame);
    let remembered_proxy = match last_applied {
        Some(LayoutEffect::SnapshotProxy { proxy_rect, .. }) => Some(proxy_rect),
        _ => None,
    };
    let cover = cover_face.or_else(|| visible(remembered_proxy).filter(|_| real_face.is_none()));
    let capture = exit_snapshot_target(effect, cover.or(real_face));
    match effect {
        LayoutEffect::PlaceRealWindow(to) => {
            visible(Some(to))?;
            let present_at = cover.is_none().then_some(real_face).flatten();
            let from = cover.or(real_face)?;
            Some(ExitCoverFlight {
                present_at,
                capture,
                from,
                to,
                lands_real_window: true,
            })
        }
        LayoutEffect::SnapshotProxy { proxy_rect, .. } => {
            visible(Some(proxy_rect))?;
            let face = cover.or(real_face)?;
            Some(ExitCoverFlight {
                present_at: cover_face.is_none().then_some(face),
                capture,
                from: face,
                to: proxy_rect,
                lands_real_window: false,
            })
        }
        LayoutEffect::ParkedRealWindow { .. } => None,
    }
}

/// The capture the exit's cover needs (Item #170 H1).
///
/// A proxy keeps the target its effect already planned. A fitting restore
/// (`PlaceRealWindow`) has no effect target, so a cover still on screen
/// supplies one from its live face. The worker's first `ResizeRequest` then
/// parks the real window at the geometry it already holds — it sits offscreen
/// behind the cover, so the write cannot be seen — and the capture lands the
/// window's current content under the flying cover instead of a stale frame
/// or blank glass.
fn rects_intersect(lhs: Rect, rhs: Rect) -> bool {
    lhs.origin.x < rhs.origin.x + rhs.size.width
        && lhs.origin.x + lhs.size.width > rhs.origin.x
        && lhs.origin.y < rhs.origin.y + rhs.size.height
        && lhs.origin.y + lhs.size.height > rhs.origin.y
}

fn exit_snapshot_target(effect: LayoutEffect, face: Option<Rect>) -> Option<SnapshotTarget> {
    effect
        .snapshot_target()
        .or_else(|| face.map(snapshot_target_for))
}
