//! The tween settle check (Item #145 ticket 3, ADR-0044 Amendment 6).
//!
//! An animation-intent write arms a bounded tween exemption (ADR-0044 §4):
//! while the application is still interpolating, judging the
//! WindowServer's frame would misread the tween as a mismatch. Once the
//! deadline passes, the settled frame is due one judgement — the
//! compositor cross-check the settled pass already runs for a written
//! window. This module only makes that check happen: the engine loop takes
//! the expired exemptions, and when it took at least one it marks the next
//! reconcile dirty.
//!
//! The mark's origin is deliberately `Background` (`DirtyMark::pass_origin`
//! has no arm for [`DirtyReason::TweenSettleCheck`]): a background pass never
//! begins a layout animation, so the corrective write stays `Instant` and
//! cannot re-arm the exemption it just consumed. The axes narrowing itself
//! belongs to the settled preview, which sees the frame the WindowServer
//! settled at.

use super::{EngineDesktop, EngineHost};
use spool_domain::{DiagnosticsReporting, DirtyReason, WindowWriting};
use std::time::Instant;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Take the tween exemptions whose deadline has passed and ask the next
    /// reconcile to judge the windows they uncovered. Nothing is marked while
    /// the table holds no expired entry, so a converged engine pays one
    /// `BTreeMap` scan per tick.
    pub(in crate::engine_host) fn expire_tween_exemptions(&mut self, now: Instant) {
        let Some(memory) = self.spaces.current_layout_memory_mut() else {
            return;
        };
        let expired = memory.expired_tween_exemptions(now);
        if expired.is_empty() {
            return;
        }
        let windows = expired.len().to_string();
        let targets: Vec<String> = expired
            .iter()
            .filter_map(|window_id| {
                let effect = memory.applied_effect(*window_id)?;
                Some(format!("{}={:?}", window_id.0, effect.frame()))
            })
            .collect();
        self.scheduler.mark_dirty(DirtyReason::TweenSettleCheck);
        self.report_state_transition("tween settle check", "windows", windows);
        if self
            .desktop_diagnostics
            .is_enabled(spool_domain::DiagnosticLevel::Debug)
        {
            self.report_state_transition("tween settle targets", "targets", targets.join(" "));
        }
    }
}
