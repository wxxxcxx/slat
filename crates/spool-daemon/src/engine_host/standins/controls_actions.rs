use super::controls::MAX_CAPABILITY_READS_PER_RECONCILE;
use super::*;
use spool_domain::{
    DirtyReason, ReadError, StandInControl, StandInControlAction, WindowControlState,
};

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Read capabilities for presented stand-ins that have none yet, at most
    /// two per reconcile. This is the only place the AX capability read runs.
    pub(in crate::engine_host) fn refresh_standin_control_capabilities(&mut self) {
        if !self.controls.enabled() {
            return;
        }
        let presented = self.standins.presented_windows();
        let presented_set = presented.iter().copied().collect::<BTreeSet<_>>();
        if self
            .controls
            .hovered
            .is_some_and(|window| !presented_set.contains(&window))
        {
            self.hide_standin_controls();
        }
        if self
            .controls
            .menu
            .as_ref()
            .is_some_and(|menu| !presented_set.contains(&menu.window))
        {
            self.close_standin_control_menu();
        }
        if self
            .controls
            .menu_hover_since
            .is_some_and(|(window, _)| !presented_set.contains(&window))
        {
            self.controls.menu_hover_since = None;
        }
        self.controls
            .capabilities
            .retain(|window, _| presented_set.contains(window));
        self.controls
            .stale_capabilities
            .retain(|window| presented_set.contains(window));
        let stale_pending = self
            .controls
            .pending
            .keys()
            .copied()
            .filter(|window| !presented_set.contains(window))
            .collect::<Vec<_>>();
        for window in stale_pending {
            self.controls.pending.remove(&window);
        }
        self.sync_control_grace();
        self.controls
            .reported_read_failures
            .retain(|window| presented_set.contains(window));
        self.controls
            .reported_z_order_failures
            .retain(|window| presented_set.contains(window));
        let mut reads = 0;
        let mut deferred_unread = false;
        for window in presented {
            let known = self.controls.capabilities.contains_key(&window);
            let stale = self.controls.stale_capabilities.contains(&window);
            if known && !stale {
                continue;
            }
            if reads >= MAX_CAPABILITY_READS_PER_RECONCILE {
                // A window that has never been read is not merely stale: its
                // cluster is withheld until the read lands, so ask the next
                // reconcile to continue the backlog. A window whose read keeps
                // failing is left for the next fact instead of looping.
                deferred_unread |=
                    !known && !self.controls.reported_read_failures.contains(&window);
                continue;
            }
            reads += 1;
            self.read_standin_control_capabilities(window);
        }
        if deferred_unread && !self.controls.accessibility_denied {
            self.scheduler
                .mark_dirty(DirtyReason::StandinCapabilityPending);
        }
    }

    /// Take the one capability read a hover reveal is waiting on, at the
    /// engine-loop boundary.
    ///
    /// The reconcile pass that normally takes this read is gated on a fresh AX
    /// window snapshot generation and spends its budget on at most two
    /// stand-ins per pass. A hover reveals nothing until its window's
    /// capabilities are known, so routing the first read only through a
    /// snapshot-gated reconcile makes the cluster wait for a full capture of
    /// every application -- the delay that shows up as a cluster fading in a
    /// second late. The read is a direct per-window Accessibility query that
    /// needs no snapshot generation, so the hovered window takes it here, one
    /// window per loop boundary, and the reveal lands in the same iteration.
    /// Still not on the pointer path: the pointer only records the hover.
    pub(in crate::engine_host) fn refresh_hovered_standin_control_capabilities(&mut self) {
        if !self.controls.enabled() || self.controls.accessibility_denied {
            return;
        }
        let Some(window) = self.controls.hovered else {
            return;
        };
        if self.controls.knows_capabilities(window) {
            return;
        }
        // A stand-in that left the screen between the pointer event and this
        // boundary has nothing to draw, and its capabilities would be dropped
        // by the next refresh anyway.
        if !self.standins.presented_windows().contains(&window) {
            return;
        }
        self.read_standin_control_capabilities(window);
    }

    /// Read one window's control capabilities and apply the result: store them
    /// and re-present the cluster and menu, or forget what was read when the
    /// window is no longer readable.
    fn read_standin_control_capabilities(&mut self, window: WindowId) {
        match self.desktop.control_capabilities(window) {
            Ok(Some(capabilities)) => {
                self.controls.capabilities.insert(window, capabilities);
                self.controls.stale_capabilities.remove(&window);
                // The full-screen fact is the confirmation a dispatched
                // fullscreen action waits for. This is the only place the
                // engine reads it, and it is a reconcile-boundary read.
                if capabilities.is_full_screen
                    && self
                        .controls
                        .pending
                        .get(&window)
                        .is_some_and(|pending| pending.action == StandInControlAction::Fullscreen)
                {
                    self.clear_control_grace(window);
                }
                self.present_standin_controls(window);
                if self.controls.menu_is_open_for(window) {
                    // A control that vanished from the window must vanish
                    // from an open menu too; a merely disabled one keeps
                    // its greyed row.
                    if capabilities
                        .availability(StandInControl::Fullscreen)
                        .available
                    {
                        self.present_standin_control_menu(window);
                    } else {
                        self.close_standin_control_menu();
                    }
                }
            }
            Ok(None) => {
                // The window is no longer readable, so what was read for
                // it is not evidence about anything on screen. Forget it
                // rather than drawing a stale cluster; a later successful
                // read (or the window's disappearance) decides the rest.
                self.controls.capabilities.remove(&window);
                self.controls.stale_capabilities.remove(&window);
            }
            Err(error @ ReadError::AccessibilityDenied) => {
                // Without Accessibility no control can be honoured, so the
                // cluster is hidden (not drawn dead) and the refusal is
                // diagnosed once in the desktop category.
                self.controls.accessibility_denied = true;
                self.hide_standin_controls();
                if !self.controls.reported_accessibility_denied {
                    self.controls.reported_accessibility_denied = true;
                    let mut fields = BTreeMap::new();
                    fields.insert("reason".into(), error.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Error,
                        "stand-in control capabilities unavailable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
            Err(error) => {
                if self.controls.reported_read_failures.insert(window) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window.0.to_string());
                    fields.insert("reason".into(), error.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Info,
                        "stand-in control capabilities unreadable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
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
        let window = change.window_id();
        if matches!(change, WindowFactChange::Vanished(_)) {
            self.controls.capabilities.remove(&window);
            self.controls.stale_capabilities.remove(&window);
        } else {
            self.controls.mark_capabilities_stale(window);
        }
        if self.controls.hovered == Some(window) && matches!(change, WindowFactChange::Vanished(_))
        {
            self.hide_standin_controls();
        }
        let Some(pending) = self.controls.pending.get(&window).copied() else {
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
        window: WindowId,
        deadline: Instant,
    ) {
        if let Some(pending) = self.controls.pending.get_mut(&window) {
            pending.deadline = deadline;
        }
    }

    /// Pin the fallback deadline of a pending action so a test can reach the
    /// engine-side confirmation without waiting the production delay.
    #[cfg(test)]
    pub(in crate::engine_host) fn set_standin_control_fallback_deadline(
        &mut self,
        window: WindowId,
        at: Instant,
    ) {
        if let Some(fallback) = self
            .controls
            .pending
            .get_mut(&window)
            .and_then(|pending| pending.fallback.as_mut())
        {
            fallback.at = at;
        }
    }

    /// Confirm writes whose fact has not arrived yet, and press the title-bar
    /// button once when it is still missing.
    ///
    /// This is the asynchronous half of a control action: it runs on the
    /// engine loop, never on the pointer path, so a slow Dock animation or a
    /// stalled button cannot freeze input. The confirming window fact normally
    /// clears the pending first; this is the bounded second look. A refused
    /// write has nothing to confirm and presses on its next tick.
    pub(in crate::engine_host) fn confirm_pending_control_actions(&mut self) {
        let now = Instant::now();
        let due = self
            .controls
            .pending
            .iter()
            .filter_map(|(window, pending)| {
                let fallback = pending.fallback?;
                (!fallback.attempted && now >= fallback.at).then_some((
                    *window,
                    pending.action,
                    fallback,
                ))
            })
            .collect::<Vec<_>>();
        for (window, action, fallback) in due {
            let control = action.control();
            if fallback.write_accepted {
                match self.desktop.control_state(window) {
                    Ok(Some(state)) if control_is_settled(action, state) => {
                        // The end state is already there even though its event
                        // did not reach the engine; nothing left to confirm.
                        self.clear_control_grace(window);
                        continue;
                    }
                    Ok(_) => self.report_control_action(
                        spool_domain::DiagnosticLevel::Notice,
                        window,
                        control,
                        "write",
                        "unconfirmed",
                        "no matching window fact arrived inside the fallback window",
                    ),
                    Err(error) => self.report_control_action(
                        spool_domain::DiagnosticLevel::Notice,
                        window,
                        control,
                        "write",
                        "unreadable",
                        &error.to_string(),
                    ),
                }
            }
            let result = match action {
                StandInControlAction::Minimize => self.writer.press_minimize_button(window),
                StandInControlAction::Fullscreen => self.writer.press_fullscreen_button(window),
                StandInControlAction::Close => unreachable!("close has no button fallback"),
            };
            match result {
                Ok(()) => self.report_control_action(
                    spool_domain::DiagnosticLevel::Notice,
                    window,
                    control,
                    "press",
                    "sent",
                    "",
                ),
                Err(error) => self.report_control_write_error(window, control, "press", &error),
            }
            if let Some(fallback) = self
                .controls
                .pending
                .get_mut(&window)
                .and_then(|pending| pending.fallback.as_mut())
            {
                fallback.attempted = true;
            }
        }
    }

    /// Expire grace periods that no fact confirmed. Called once per engine
    /// loop; this is not an extra timer, it rides the existing tick.
    pub(in crate::engine_host) fn expire_standin_control_actions(&mut self) {
        let now = Instant::now();
        let expired = self
            .controls
            .pending
            .iter()
            .filter(|(_, pending)| now >= pending.deadline)
            .map(|(window, pending)| (*window, pending.action))
            .collect::<Vec<_>>();
        let expired_any = !expired.is_empty();
        for (window, action) in expired {
            self.controls.pending.remove(&window);
            let level = match action {
                StandInControlAction::Fullscreen => spool_domain::DiagnosticLevel::Error,
                StandInControlAction::Close | StandInControlAction::Minimize => {
                    spool_domain::DiagnosticLevel::Notice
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
            self.sync_control_grace();
            self.scheduler.mark_dirty(DirtyReason::ControlActionGrace);
        }
    }

    /// The second fullscreen confirmation: a Space change after the window has
    /// left the layout means the move into its FullscreenApp Space landed.
    pub(in crate::engine_host) fn confirm_fullscreen_grace_after_space_change(&mut self) {
        let layout = self.engine.tiling_window_ids();
        let confirmed = self
            .controls
            .pending
            .iter()
            .filter(|(window, pending)| {
                pending.action == StandInControlAction::Fullscreen && !layout.contains(window)
            })
            .map(|(window, _)| *window)
            .collect::<Vec<_>>();
        for window in confirmed {
            self.clear_control_grace(window);
        }
    }

    fn clear_control_grace(&mut self, window: WindowId) {
        if self.controls.pending.remove(&window).is_some() {
            self.sync_control_grace();
            self.scheduler.mark_dirty(DirtyReason::ControlActionGrace);
        }
    }

    /// Publish the grace set to the stand-in host so it stops ordering the
    /// cover in front of the real window that reveal just raised.
    pub(in crate::engine_host) fn sync_control_grace(&mut self) {
        let windows = self
            .controls
            .pending
            .keys()
            .copied()
            .collect::<BTreeSet<_>>();
        self.standins.set_control_grace(&windows);
    }
}

/// Whether one control action's target fact is already true.
///
/// This is the engine-side confirmation: the window fact stream is the first
/// source, and a direct [`spool_domain::WindowReading::control_state`] read at
/// the fallback deadline is the second. Close has no button fallback, so it
/// never reaches here.
fn control_is_settled(action: StandInControlAction, state: WindowControlState) -> bool {
    match action {
        StandInControlAction::Minimize => state.is_minimized,
        StandInControlAction::Fullscreen => state.is_full_screen,
        StandInControlAction::Close => false,
    }
}
