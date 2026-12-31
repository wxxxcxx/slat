use super::*;
use slat_domain::Point;
use slat_engine::DirtyReason;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    #[cfg(test)]
    pub(in crate::engine_host) fn controls_are_pending_for(&self, window: LogicalWindowId) -> bool {
        self.controls.is_pending(window)
    }

    /// Whether the pointer currently rests on a presented stand-in in the
    /// pointer's Visible Space. Hover itself is presentation-only, so this
    /// never diagnoses a Space refusal.
    pub(in crate::engine_host) fn update_standin_control_hover(&mut self, point: Point) {
        if !self.controls.enabled() {
            return;
        }
        let Some(window) = self.standins.hit_test(point) else {
            self.clear_standin_control_hover();
            return;
        };
        if !self.stand_in_is_in_pointer_space_quiet(window, point) {
            self.clear_standin_control_hover();
            return;
        }
        if self.controls.hovered != Some(window) {
            if let Some(previous) = self.controls.hovered.replace(window) {
                // A focused stand-in keeps its cluster after the pointer
                // leaves; an unfocused one fades out.
                self.present_standin_controls(previous);
            }
            // Visibility belongs to `present_standin_controls`: it withholds
            // the cluster until the window's capabilities are known instead of
            // revealing a row of dead buttons.
            self.present_standin_controls(window);
            if !self.controls.knows_capabilities(window) {
                // Accessibility is never read on the pointer path. Ask the
                // next reconcile boundary to take the read that unblocks the
                // cluster.
                self.scheduler
                    .mark_dirty(DirtyReason::StandinCapabilityPending);
            }
        }
        let hovered_control = self.standin_control_at(point, window);
        if self.controls.hovered_control != hovered_control {
            self.controls.hovered_control = hovered_control;
            self.present_standin_controls(window);
        }
    }

    /// Drop the pointer hover without a hard hide.
    ///
    /// A stand-in that represents the focused window stays visible (all grey)
    /// once the pointer leaves; the re-present decides that from the focus
    /// fact. This is why leaving the pointer is not `hide_standin_controls`.
    pub(super) fn clear_standin_control_hover(&mut self) {
        self.controls.hovered_control = None;
        self.controls.pressed = None;
        if let Some(previous) = self.controls.hovered.take() {
            self.present_standin_controls(previous);
        }
    }

    /// Recompute every presented stand-in's cluster after the focus fact
    /// changed. A focused stand-in draws its colours; one that just lost focus
    /// goes grey, and one that is neither hovered nor focused hides completely.
    pub(in crate::engine_host) fn refresh_standin_control_visibility(&mut self) {
        if !self.controls.enabled() {
            return;
        }
        let presented: Vec<LogicalWindowId> =
            self.standins.presented_all().map(|s| s.logical).collect();
        for window in presented {
            self.present_standin_controls(window);
        }
    }

    /// Hide every stand-in's cluster and title band without deriving the
    /// visibility again. Space switches, display changes, dismissal, Stage
    /// Manager pauses and daemon stop use this so a stale cluster is never
    /// left on screen, even for a stand-in that still holds focus.
    pub(in crate::engine_host) fn hide_standin_controls(&mut self) {
        self.controls.hovered_control = None;
        self.controls.pressed = None;
        let mut windows: Vec<LogicalWindowId> =
            self.standins.presented_all().map(|s| s.logical).collect();
        if let Some(hovered) = self.controls.hovered.take() {
            windows.push(hovered);
        }
        for window in windows {
            self.standins.set_controls_visible(window, false);
        }
    }

    /// Forget the visible per-window control state. Used when the Space or
    /// display inventory changed. The capability entries stay drawable: the
    /// windows themselves did not change, and a re-presented stand-in must not
    /// flash a dead cluster while the confirming read is pending. Every entry
    /// is marked stale so the next reconcile re-confirms it.
    pub(in crate::engine_host) fn clear_standin_controls(&mut self) {
        self.hide_standin_controls();
        for window in self
            .controls
            .capabilities
            .keys()
            .copied()
            .collect::<Vec<_>>()
        {
            self.controls.mark_capabilities_stale(window);
        }
        self.controls.reported_read_failures.clear();
        self.controls.reported_z_order_failures.clear();
        self.controls.reported_z_order_space_failures.clear();
        self.controls.accessibility_denied = false;
    }

    /// Tiling-off and every other "stand-ins are gone" reset: forget the grace
    /// periods and the capability entries too, because no cover will consume
    /// them any more.
    pub(in crate::engine_host) fn reset_standin_controls(&mut self) {
        self.clear_standin_controls();
        self.controls.capabilities.clear();
        self.controls.stale_capabilities.clear();
        self.controls.pending.clear();
    }
}
