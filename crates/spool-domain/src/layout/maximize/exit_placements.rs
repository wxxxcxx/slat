//! The Maximize exit plan: one window's restored presentation and the pass
//! that applies it through the settled prepare/write/finish path.

use super::super::containment::WindowTileState;
use super::super::effect::{LayoutEffect, WriteNote, apply_effect, apply_effect_from_park};
use super::super::reconcile::LayoutMemory;
use super::super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
    StandInCoverFlight,
};
use super::super::transitions::FrameTransition;
use super::maximize_transition;
use crate::{
    DiagnosticsReporting, FrameAnimationSpec, LayoutConfig, LogicalWindowId, Rect, SnapshotTarget,
    StandInContent, StandInMode, StandInPresenter, WindowWriting, WriteIntent,
    ids::legacy_logical_to_surface,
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
    // An animated target flight hands its visible motion to the cover, so every
    // neighbour waits until that cover's endpoint instead of reappearing while
    // the cover is still mid-flight (Item #196).
    let target_has_cover_flight = placements
        .iter()
        .find(|placement| placement.window_id == target)
        .is_some_and(|placement| {
            let effect = LayoutEffect::from_state(&placement.state);
            let last_applied = memory.last_applied.get(&target).copied();
            let from = last_applied.map(|applied| applied.frame());
            exit_cover_flight(
                target,
                effect,
                last_applied,
                from,
                config,
                screen_bounds,
                standins,
            )
            .is_some()
        });
    for placement in placements {
        let window_id = placement.window_id;
        if window_id != target && target_has_cover_flight {
            report.deferred_exit_siblings.push(window_id);
            continue;
        }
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
            // The cover carries the visible motion: substitute it first when
            // the real window is what the user can see, then park the real
            // window behind it (invisible, so `Instant`). The cover is
            // presented at the live face, not at the effect's `proxy_rect`
            // the way `prepare_effect` does: presenting at the destination
            // first would teleport the cover before its flight starts.
            if let Some(face) = flight.present_at {
                standins.set_mode(window_id, StandInMode::Transition);
                standins.present(window_id, face, StandInContent::Snapshot(None));
            }
            // The cover needs one capture of the real window's current content
            // (Item #170 H1): without it the presenter falls back to the stale
            // `last_screenshots` frame or blank glass for the whole flight.
            if let Some(snapshot) = flight.capture {
                standins.register_snapshot(window_id, snapshot);
            }
            if flight.present_at.is_some() {
                let park_at = match effect {
                    LayoutEffect::SnapshotProxy { offscreen_rect, .. } => offscreen_rect,
                    LayoutEffect::PlaceRealWindow(_) | LayoutEffect::ParkedRealWindow { .. } => {
                        super::super::containment::calculate_offscreen_rect(
                            flight.from.size,
                            screen_bounds,
                            config.offscreen_corner,
                        )
                    }
                };
                report.writes += 1;
                report.written_windows.push(window_id);
                if let Err(error) = writer.write(
                    legacy_logical_to_surface(window_id),
                    WriteIntent::park(park_at),
                ) {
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
                lands_real_window: flight.lands_real_window,
            });
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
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
    if !(config.window_frame_animation && FrameAnimationSpec::from_layout_config(config).is_some())
    {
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
fn exit_snapshot_target(effect: LayoutEffect, face: Option<Rect>) -> Option<SnapshotTarget> {
    effect.snapshot_target().or_else(|| {
        face.map(|face| SnapshotTarget {
            target_aspect_ratio: if face.size.height > 0.0 {
                face.size.width / face.size.height
            } else {
                1.0
            },
            best_capture_size: face.size,
        })
    })
}
