//! Test seam: drive a host's in-flight frame timelines to their end.
//!
//! ADR-0046 moved the layout write's frames to the engine loop, so a test
//! that asserts the landed geometry after a command has to advance the
//! timeline the command started. The steps use injected timestamps: the
//! animator never reads the wall clock, so a configured transition settles
//! deterministic and instantly.

use super::*;
use std::time::{Duration, Instant};

/// Advance every frame timeline of `host` past its duration, in 10 ms steps.
/// The window is generous because a queued continuation starts only after the
/// current segment ends, so one call may have to cover two configured
/// segments (2 × 700 ms at the built-in default).
pub(crate) fn settle_frame_animations<D, W, G>(host: &mut EngineHost<D, W, G>)
where
    D: crate::engine_host::writers::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    let start = Instant::now();
    for step in 0..=170 {
        host.advance_frame_animations(start + Duration::from_millis(step * 10));
        host.drain_transition_completions();
    }
}
