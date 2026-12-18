//! Frame Animation: the engine's own stand-in timeline.
//!
//! Item #196 ticket 03 removed the real-window AX per-frame track. A changed
//! window's visible motion is carried by a Spool-owned stand-in: takeoff hands
//! one `NSAnimationContext` tween to AppKit and the engine only waits for the
//! episode deadline before landing the exact target (ADR-0047 Amendment). The
//! real window only takes one instant `Park` or `Unpark` write at the
//! episode's endpoints.

mod advance;
mod interrupt;
mod stand_in;
mod state;
pub(in crate::engine_host) use state::{FrameAnimator, StandInFrameAnimation};

use super::*;
use spool_domain::LogicalWindowId;
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, FrameAnimationSpec, SpaceId, frame_rate_ceiling_hz,
    frame_write_axes,
};
use std::collections::BTreeSet;
use std::time::Instant;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Whether a stand-in frame timeline currently owns `window_id`. The
    /// Split Handle drag takes an in-flight window over from its current
    /// stand-in frame without landing the real window.
    pub(in crate::engine_host) fn has_stand_in_frame_animation(
        &self,
        window_id: LogicalWindowId,
    ) -> bool {
        self.frame_animator.stand_ins.contains_key(&window_id)
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn frame_animation_hz(&self) -> u32 {
        self.frame_animator.clock.hz
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn frame_animation(
        &self,
        window_id: WindowId,
    ) -> Option<StandInFrameAnimation> {
        self.frame_animator
            .stand_ins
            .get(&LogicalWindowId(u64::from(window_id.0)))
            .copied()
    }
}
