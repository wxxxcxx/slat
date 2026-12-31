//! Engine-side control action confirmation, fallback and grace expiry.

use super::*;
use slat_engine::DirtyReason;
use slat_platform_api::legacy::{StandInControlAction, WindowControlState};

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Refresh control capabilities in the implementation-package host and
    /// confirm fullscreen grace entries from the updated capability facts.
    pub(in crate::engine_host) fn refresh_standin_control_capabilities(&mut self) {
        let deferred = self
            .standins
            .refresh_controls_capabilities(self.focus_event());
        let presented: BTreeSet<LogicalWindowId> =
            self.standins.presented_all().map(|s| s.logical).collect();
        self.control_grace.retain_presented(&presented);
        let fullscreen = self.control_grace.fullscreen_windows_not_in(&[]);
        for window in fullscreen {
            if self
                .standins
                .control_capabilities(window)
                .is_some_and(|capabilities| capabilities.is_full_screen)
            {
                self.clear_control_grace(window);
            }
        }
        if deferred {
            self.scheduler
                .mark_dirty(DirtyReason::StandinCapabilityPending);
        }
    }

    pub(in crate::engine_host) fn refresh_hovered_standin_control_capabilities(&mut self) {
        self.standins
            .refresh_hovered_capabilities(self.focus_event());
    }

    /// A window fact arrived. Its Accessibility capabilities may have changed,
    /// so the last known entry is marked stale and confirmed at the next
    /// reconcile boundary; the cluster keeps drawing the last known state
    /// meanwhile. A vanished window's entry is forgotten because that window
    /// identity ended.
    pub(in crate::engine_host) fn on_standin_control_window_fact(
        &mut self,
        change: WindowFactChange,
    ) {
        let Some(window) = self.logical_for_surface(change.window_id()) else {
            return;
        };
        let vanished = matches!(change, WindowFactChange::Vanished(_));
        self.standins
            .on_control_window_fact(window, vanished, self.focus_event());
        let Some(pending) = self.control_grace.get(window) else {
            return;
        };
        let confirmed = match pending.action {
            StandInControlAction::Close => matches!(change, WindowFactChange::Vanished(_)),
            StandInControlAction::Minimize => matches!(
                change,
                WindowFactChange::Minimized(_) | WindowFactChange::Restored(_)
            ),
            StandInControlAction::Fullscreen => false,
        };
        if confirmed {
            self.clear_control_grace(window);
        }
    }

    /// Pin the grace deadline of a pending action so a test can hold the grace
    /// period across an engine loop without changing the production timeout.
    #[cfg(test)]
    pub(in crate::engine_host) fn set_standin_control_grace_deadline(
        &mut self,
        window: LogicalWindowId,
        deadline: Instant,
    ) {
        self.control_grace.set_deadline(window, deadline);
    }

    /// Pin the fallback deadline of a pending action so a test can reach the
    /// engine-side confirmation without waiting the production delay.
    #[cfg(test)]
    pub(in crate::engine_host) fn set_standin_control_fallback_deadline(
        &mut self,
        window: LogicalWindowId,
        at: Instant,
    ) {
        self.control_grace.set_fallback_deadline(window, at);
    }

    /// Confirm writes whose fact has not arrived yet, and press the title-bar
    /// button once when it is still missing.
    ///
    /// This is the asynchronous half of a control action: it runs on the
    /// engine loop, never on the pointer path, so a slow Dock animation or a
    /// stalled button cannot freeze input. The confirming window fact normally
    /// clears the pending first; this is the bounded second look. A refused
    /// write has nothing to confirm and presses on its next tick.
    pub(in crate::engine_host) fn confirm_pending_control_actions_at(&mut self, now: Instant) {
        let due = self.control_grace.due_fallbacks(now);
        for (window, action, fallback) in due {
            let control = action.control();
            let Some(surface) = self.active_surface(window) else {
                self.clear_control_grace(window);
                continue;
            };
            if fallback.write_accepted {
                match self.desktop.control_state(surface) {
                    Ok(Some(state)) if control_is_settled(action, state) => {
                        // The end state is already there even though its event
                        // did not reach the engine; nothing left to confirm.
                        self.clear_control_grace(window);
                        continue;
                    }
                    Ok(_) => self.report_control_action(
                        slat_platform_api::legacy::DiagnosticLevel::Notice,
                        window,
                        control,
                        "write",
                        "unconfirmed",
                        "no matching window fact arrived inside the fallback window",
                    ),
                    Err(error) => self.report_control_action(
                        slat_platform_api::legacy::DiagnosticLevel::Notice,
                        window,
                        control,
                        "write",
                        "unreadable",
                        &error.to_string(),
                    ),
                }
            }
            let result = match action {
                StandInControlAction::Minimize => self.writer.press_minimize_button(surface),
                StandInControlAction::Fullscreen => self.writer.press_fullscreen_button(surface),
                StandInControlAction::Close => unreachable!("close has no button fallback"),
            };
            match result {
                Ok(()) => self.report_control_action(
                    slat_platform_api::legacy::DiagnosticLevel::Notice,
                    window,
                    control,
                    "press",
                    "sent",
                    "",
                ),
                Err(error) => self.report_control_write_error(window, control, "press", &error),
            }
            self.control_grace.mark_fallback_attempted(window);
        }
    }

    /// Expire grace periods that no fact confirmed. Called once per engine
    /// loop; this is not an extra timer, it rides the existing tick.
    pub(in crate::engine_host) fn expire_standin_control_actions_at(&mut self, now: Instant) {
        let expired = self.control_grace.expired(now);
        let expired_any = !expired.is_empty();
        for (window, action) in expired {
            self.control_grace.remove(window);
            let level = match action {
                StandInControlAction::Fullscreen => {
                    slat_platform_api::legacy::DiagnosticLevel::Error
                }
                StandInControlAction::Close | StandInControlAction::Minimize => {
                    slat_platform_api::legacy::DiagnosticLevel::Notice
                }
            };
            self.report_control_action(
                level,
                window,
                action.control(),
                "grace-expired",
                "timeout",
                "no matching window fact arrived",
            );
        }
        if expired_any {
            self.scheduler.mark_dirty(DirtyReason::ControlActionGrace);
        }
    }

    /// The second fullscreen confirmation: a Space change after the window has
    /// left the layout means the move into its FullscreenApp Space landed.
    pub(in crate::engine_host) fn confirm_fullscreen_grace_after_space_change(&mut self) {
        let layout = self.spaces.tiling_window_ids();
        let confirmed = self.control_grace.fullscreen_windows_not_in(&layout);
        for window in confirmed {
            self.clear_control_grace(window);
        }
    }

    fn clear_control_grace(&mut self, window: LogicalWindowId) {
        if self.control_grace.remove(window).is_some() {
            self.scheduler.mark_dirty(DirtyReason::ControlActionGrace);
        }
    }

    /// The live handle to the Control Action Grace fact. The stand-in host
    /// and the writers share this same map; there is no pushed copy.
    pub(in crate::engine_host) fn control_grace(&self) -> ControlGrace {
        self.control_grace.clone()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn confirm_pending_control_actions(&mut self) {
        self.confirm_pending_control_actions_at(Instant::now());
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn expire_standin_control_actions(&mut self) {
        self.expire_standin_control_actions_at(Instant::now());
    }
}

/// Whether one control action's target fact is already true.
///
/// This is the engine-side confirmation: the window fact stream is the first
/// source, and a direct [`slat_platform_api::legacy::WindowReading::control_state`] read at
/// the fallback deadline is the second. Close has no button fallback, so it
/// never reaches here.
fn control_is_settled(action: StandInControlAction, state: WindowControlState) -> bool {
    match action {
        StandInControlAction::Minimize => state.is_minimized,
        StandInControlAction::Fullscreen => state.is_full_screen,
        StandInControlAction::Close => false,
    }
}
