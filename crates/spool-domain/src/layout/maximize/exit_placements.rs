//! The Maximize exit plan: one window's restored presentation and the pass
//! that applies it through the settled prepare/write/finish path.

use super::super::containment::WindowTileState;
use super::super::effect::{LayoutEffect, WriteNote, apply_effect};
use super::super::reconcile::LayoutMemory;
use super::super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
};
use super::maximize_transition;
use crate::{DiagnosticsReporting, LayoutConfig, Rect, StandInPresenter, WindowId, WindowWriting};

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
