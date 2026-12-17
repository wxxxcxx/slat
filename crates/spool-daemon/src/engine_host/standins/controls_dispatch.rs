use super::control_grace::{ControlFallback, PendingControlAction};
use super::*;
use spool_domain::{
    Reach, StandInControl, StandInControlAction, TransitionKind, WindowWriteError, WriteAxes,
    WriteIntent, WriteKind,
};
use std::collections::BTreeMap;
use std::time::Duration;

#[cfg(test)]
fn control_grace_timeout(_action: StandInControlAction) -> Duration {
    Duration::ZERO
}

#[cfg(not(test))]
fn control_grace_timeout(action: StandInControlAction) -> Duration {
    match action {
        StandInControlAction::Fullscreen => Duration::from_secs(4),
        StandInControlAction::Close | StandInControlAction::Minimize => {
            Duration::from_millis(1_500)
        }
    }
}

/// How long a control write gets to show up as a fact before the engine
/// presses the title-bar button from its loop.
///
/// The write is sub-millisecond; this is the fact's window, not the write's.
/// A minimize's `WindowMinimized` fact normally arrives well before this, and
/// the direct `control_state` read at the deadline is the second confirmation.
/// Full screen owns a Space transition, so its window is longer. Both are
/// shorter than their grace so the button result is known before the grace
/// expires.
#[cfg(test)]
fn control_fallback_delay(_action: StandInControlAction) -> Duration {
    // Tests pin the fallback explicitly so an unrelated engine tick never
    // presses a button behind their back.
    Duration::from_secs(3_600)
}

#[cfg(not(test))]
fn control_fallback_delay(action: StandInControlAction) -> Duration {
    match action {
        StandInControlAction::Minimize => Duration::from_millis(800),
        StandInControlAction::Fullscreen => Duration::from_secs(2),
        StandInControlAction::Close => Duration::from_secs(3_600),
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// A reveal write from the grace path itself must bypass the suppression
    /// wrapper; this is the low-level writer call.
    pub(super) fn dispatch_standin_control(
        &mut self,
        window: LogicalWindowId,
        control: StandInControl,
    ) {
        let Some(capabilities) = self.controls.capabilities(window) else {
            return;
        };
        if !capabilities.availability(control).is_actionable() {
            return;
        }
        let Some(surface) = self.active_surface(window) else {
            return;
        };
        let action = match control {
            StandInControl::Close => StandInControlAction::Close,
            StandInControl::Minimize => StandInControlAction::Minimize,
            StandInControl::Fullscreen => StandInControlAction::Fullscreen,
        };
        // The action owns this window's next frame: a frame timeline an
        // animated layout write started must not land behind the action.
        self.forget_frame_animation(surface);
        self.controls.pending.insert(
            window,
            PendingControlAction {
                action,
                deadline: Instant::now() + control_grace_timeout(action),
                // Set by the dispatch below, once the write outcome is known.
                fallback: None,
            },
        );
        self.hide_standin_controls();
        self.report_control_action(
            spool_domain::DiagnosticLevel::Notice,
            window,
            control,
            "dispatch",
            "sent",
            "",
        );

        // Minimizing has no sheet or animation to show, so it is the one
        // action that deliberately leaves the window parked.
        if control == StandInControl::Minimize {
            self.dispatch_minimize(window);
            return;
        }

        // Reveal-first: put the real window where the user is looking and
        // raise it before pressing. The write goes straight to the low-level
        // writer because the grace wrapper would otherwise drop it.
        if let Some(rect) = self.standins.stand_in_rect(window) {
            // An application may clamp the write up to its minimum size. A
            // known capture size lets the reveal start centred on the stand-in
            // instead of overflowing only to the right and bottom.
            let target = self
                .standins
                .standin_snapshot_target(window)
                .map(|target| centered_reveal(rect, target.best_capture_size))
                .unwrap_or(rect);
            if let Err(error) = self.writer.write(
                surface,
                WriteIntent {
                    frame: target,
                    kind: WriteKind::Place {
                        transition: TransitionKind::Instant,
                        reach: Reach::Visible,
                        clamping: false,
                        pid: None,
                        interactive: true,
                        axes: WriteAxes::Full,
                    },
                },
            ) {
                self.report_control_write_error(window, control, "reveal", &error);
            }
        }
        if let Err(error) = self.writer.activate(surface) {
            self.report_control_write_error(window, control, "activate", &error);
        }
        match control {
            StandInControl::Close => match self.writer.close(surface) {
                Ok(()) => self.report_control_press(window, control),
                Err(error) => self.report_control_write_error(window, control, "press", &error),
            },
            // The application owns the animation into its FullscreenApp Space.
            // The stand-in stays presented until a fact confirms the move, so
            // the cover never disappears before the real window is visible.
            // The write only issues the request; the confirmation and the
            // bounded button fallback ride later engine-loop ticks.
            StandInControl::Fullscreen => match self.writer.enter_fullscreen(surface) {
                Ok(()) => {
                    self.schedule_control_fallback(window, true);
                    self.report_control_action(
                        spool_domain::DiagnosticLevel::Notice,
                        window,
                        control,
                        "write",
                        "sent",
                        "",
                    );
                }
                Err(error) => {
                    self.schedule_control_fallback(window, false);
                    self.report_control_write_error(window, control, "write", &error);
                }
            },
            StandInControl::Minimize => unreachable!("minimize is dispatched above"),
        }
    }

    /// Minimize the real window without revealing it.
    ///
    /// This only issues the `AXMinimized` write and returns. The write is
    /// sub-millisecond; the Dock animation and its fact are confirmed on a
    /// later engine loop, which is also where the title-bar button is pressed
    /// if the fact never arrives. The window is never activated: activation is
    /// not part of minimizing and AXRaise/AXMain on a minimized window is what
    /// used to restore it again.
    pub(super) fn dispatch_minimize(&mut self, window: LogicalWindowId) {
        let control = StandInControl::Minimize;
        let Some(surface) = self.active_surface(window) else {
            return;
        };
        match self.writer.minimize(surface) {
            Ok(()) => {
                self.schedule_control_fallback(window, true);
                self.report_control_action(
                    spool_domain::DiagnosticLevel::Notice,
                    window,
                    control,
                    "write",
                    "sent",
                    "",
                );
            }
            Err(error) => {
                // A refused write is still worth the bounded button fallback,
                // but the refusal itself is reported so the two stages stay
                // distinguishable.
                self.schedule_control_fallback(window, false);
                self.report_control_write_error(window, control, "write", &error);
            }
        }
    }

    /// Arm the engine-side confirmation for a pending control action.
    ///
    /// `write_accepted` decides whether the engine waits for the fact before
    /// pressing. A refused write has nothing to wait for, so its fallback is
    /// due on the next tick.
    pub(super) fn schedule_control_fallback(
        &mut self,
        window: LogicalWindowId,
        write_accepted: bool,
    ) {
        let Some(pending) = self.controls.pending.get(window) else {
            return;
        };
        if pending.action == StandInControlAction::Close {
            return;
        }
        let delay = if write_accepted {
            control_fallback_delay(pending.action)
        } else {
            Duration::ZERO
        };
        self.controls.pending.set_fallback(
            window,
            ControlFallback {
                write_accepted,
                at: Instant::now() + delay,
                attempted: false,
            },
        );
    }

    pub(super) fn report_control_press(&self, window: LogicalWindowId, control: StandInControl) {
        self.report_control_action(
            spool_domain::DiagnosticLevel::Notice,
            window,
            control,
            "press",
            "sent",
            "",
        );
    }

    pub(super) fn report_control_write_error(
        &self,
        window: LogicalWindowId,
        control: StandInControl,
        action: &str,
        error: &WindowWriteError,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), self.window_label(window).to_string());
        fields.insert("control".into(), control.as_str().into());
        fields.insert("action".into(), action.into());
        fields.insert("outcome".into(), "failed".into());
        fields.insert("reason".into(), error.to_string());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "stand-in control write failed",
            fields,
            BTreeMap::new(),
        ));
    }

    pub(super) fn report_control_action(
        &self,
        level: spool_domain::DiagnosticLevel,
        window: LogicalWindowId,
        control: StandInControl,
        action: &str,
        outcome: &str,
        reason: &str,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), self.window_label(window).to_string());
        fields.insert("control".into(), control.as_str().into());
        fields.insert("action".into(), action.into());
        fields.insert("outcome".into(), outcome.into());
        if !reason.is_empty() {
            fields.insert("reason".into(), reason.into());
        }
        self.diagnostics.report(DiagnosticEvent::new(
            level,
            "standin control action",
            fields,
            BTreeMap::new(),
        ));
    }
}

/// A reveal frame of `size` centred on the stand-in, so an application that
/// clamps to a larger minimum still starts its animation from the middle of
/// what the user is looking at.
fn centered_reveal(standin: spool_domain::Rect, size: spool_domain::Size) -> spool_domain::Rect {
    spool_domain::Rect::new(
        standin.origin.x + (standin.size.width - size.width) / 2.0,
        standin.origin.y + (standin.size.height - size.height) / 2.0,
        size.width,
        size.height,
    )
}
