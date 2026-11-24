//! Stand-in controls inside Snapshot Proxy stand-ins.
//!
//! The engine owns every decision here: which controls exist, when the cluster
//! is visible, which button a press landed on, and whether the action may be
//! dispatched. The platform only draws and animates. No pointer path reads AX:
//! capabilities are probed at the reconcile boundary and cached per window.

use super::{ActivationSpaceOrigin, EngineHost};
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, DirtyReason, Point, ReadError, StandInControl,
    StandInControlAction, StandInControlCapabilities, StandInControlState,
    StandInControlsPresentation, StandInControlsPresentationSpec, Window, WindowFactChange,
    WindowId, WindowWriteError, WindowWriting, contains_point, standin_control_cluster,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// One control action may touch its window for this long before the next
/// reconcile may lay that window out again. Facts normally clear the grace much
/// earlier; the timeout is the "the app never answered" fallback.
#[cfg(test)]
fn control_grace_timeout() -> Duration {
    Duration::ZERO
}

#[cfg(not(test))]
fn control_grace_timeout() -> Duration {
    Duration::from_millis(1_500)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PressedControl {
    window: WindowId,
    control: StandInControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PendingControlAction {
    action: StandInControlAction,
    deadline: Instant,
}

/// Everything the engine remembers about stand-in controls.
pub(super) struct StandInControlsState {
    spec: StandInControlsPresentationSpec,
    hovered: Option<WindowId>,
    hovered_control: Option<StandInControl>,
    pressed: Option<PressedControl>,
    capabilities: BTreeMap<WindowId, StandInControlCapabilities>,
    pending: BTreeMap<WindowId, PendingControlAction>,
    /// Capability reads that failed, so each window is diagnosed once rather
    /// than on every reconcile.
    reported_read_failures: BTreeSet<WindowId>,
    /// Windows whose z-order inventory read failed, so the fail-open decision
    /// is diagnosed once per window rather than on every press.
    reported_z_order_failures: BTreeSet<WindowId>,
    reported_accessibility_denied: bool,
    /// Accessibility is refused, so no capability can be read and no control
    /// may be drawn.
    accessibility_denied: bool,
}

impl StandInControlsState {
    pub(super) fn new(spec: StandInControlsPresentationSpec) -> Self {
        Self {
            spec,
            hovered: None,
            hovered_control: None,
            pressed: None,
            capabilities: BTreeMap::new(),
            pending: BTreeMap::new(),
            reported_read_failures: BTreeSet::new(),
            reported_z_order_failures: BTreeSet::new(),
            reported_accessibility_denied: false,
            accessibility_denied: false,
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.spec.enabled
    }

    pub(super) fn pressed(&self) -> Option<PressedControl> {
        self.pressed
    }

    pub(super) fn pending(&self) -> &BTreeMap<WindowId, PendingControlAction> {
        &self.pending
    }

    pub(super) fn is_pending(&self, window: WindowId) -> bool {
        self.pending.contains_key(&window)
    }

    pub(super) fn capabilities(&self, window: WindowId) -> Option<StandInControlCapabilities> {
        self.capabilities.get(&window).copied()
    }
}

fn is_wired(control: StandInControl) -> bool {
    // Fullscreen stays drawn disabled until its ticket lands.
    matches!(control, StandInControl::Close | StandInControl::Minimize)
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    #[cfg(test)]
    pub(super) fn controls_are_pending_for(&self, window: WindowId) -> bool {
        self.controls.is_pending(window)
    }

    /// Whether the pointer currently rests on a presented stand-in in the
    /// pointer's Visible Space. Hover itself is presentation-only, so this
    /// never diagnoses a Space refusal.
    pub(super) fn update_standin_control_hover(&mut self, point: Point) {
        if !self.controls.enabled() {
            return;
        }
        let Some(window) = self.standins.stand_in_at(point) else {
            self.hide_standin_controls();
            return;
        };
        if !self.stand_in_is_in_pointer_space_quiet(window, point) {
            self.hide_standin_controls();
            return;
        }
        if self.controls.hovered != Some(window) {
            if let Some(previous) = self.controls.hovered.replace(window) {
                self.standins.set_controls_visible(previous, false);
                self.present_standin_controls(previous);
            }
            self.standins.set_controls_visible(window, true);
            self.present_standin_controls(window);
        }
        let hovered_control = self.standin_control_at(point, window);
        if self.controls.hovered_control != hovered_control {
            self.controls.hovered_control = hovered_control;
            self.present_standin_controls(window);
        }
    }

    /// Drop the visible cluster without touching any window. Space switches,
    /// display changes, dismissal, Stage Manager pauses and daemon stop use
    /// this so a stale cluster is never left on screen.
    pub(super) fn hide_standin_controls(&mut self) {
        if let Some(window) = self.controls.hovered.take() {
            self.standins.set_controls_visible(window, false);
            self.present_standin_controls(window);
        }
        self.controls.hovered_control = None;
        self.controls.pressed = None;
    }

    /// Forget every per-window control state. Used when the Space or display
    /// inventory changed; capability probes run again on the next reconcile.
    pub(super) fn clear_standin_controls(&mut self) {
        self.hide_standin_controls();
        self.controls.capabilities.clear();
        self.controls.reported_read_failures.clear();
        self.controls.reported_z_order_failures.clear();
        self.controls.accessibility_denied = false;
    }

    /// Record a MouseDown that landed on a visible, enabled control. Returns
    /// true when the press belongs to the cluster, in which case the caller
    /// must not fall through to the ordinary stand-in focus path.
    pub(super) fn begin_standin_control_press(&mut self, point: Point) -> bool {
        if !self.controls.enabled() {
            return false;
        }
        let Some(window) = self.controls.hovered else {
            return false;
        };
        if self.standins.stand_in_at(point) != Some(window) {
            return false;
        }
        if self.controls.is_pending(window) {
            return false;
        }
        let Some(control) = self.standin_control_at(point, window) else {
            return false;
        };
        self.controls.pressed = Some(PressedControl { window, control });
        self.controls.hovered_control = Some(control);
        self.present_standin_controls(window);
        true
    }

    /// Mouse motion while a control is held. Leaving the hit rect cancels the
    /// press, exactly like a native button. Returns whether a press was active
    /// so the caller can skip other pointer work.
    pub(super) fn update_standin_control_drag(&mut self, point: Point) -> bool {
        let Some(pressed) = self.controls.pressed else {
            return false;
        };
        if self.controls.hovered != Some(pressed.window) {
            return false;
        }
        let still_inside = self.standin_control_at(point, pressed.window) == Some(pressed.control);
        if !still_inside {
            self.controls.pressed = None;
            self.present_standin_controls(pressed.window);
        }
        true
    }

    /// MouseUp on a control. Dispatch only when the pointer is still on the
    /// same hit rect and the stand-in is really the topmost WindowServer
    /// window under the pointer.
    pub(super) fn finish_standin_control_press(&mut self, point: Point) -> bool {
        let Some(pressed) = self.controls.pressed.take() else {
            return false;
        };
        self.present_standin_controls(pressed.window);
        let same = self.standins.stand_in_at(point) == Some(pressed.window)
            && self.standin_control_at(point, pressed.window) == Some(pressed.control);
        if !same {
            return true;
        }
        if !self.standin_control_z_order_ok(pressed.window, point) {
            self.report_control_action(
                spool_domain::DiagnosticLevel::Notice,
                pressed.window,
                pressed.control,
                "dispatch",
                "refused",
                "the stand-in is not the topmost window under the pointer",
            );
            return true;
        }
        self.dispatch_standin_control(pressed.window, pressed.control);
        true
    }

    /// The control under `point` that the engine would act on: present,
    /// enabled, and wired. Disabled and missing controls never intercept.
    fn standin_control_at(&self, point: Point, window: WindowId) -> Option<StandInControl> {
        let rect = self.standins.stand_in_rect(window)?;
        let controls = self.drawn_control_list(window);
        let layout = standin_control_cluster(rect, &controls, &self.controls.spec)?;
        let capabilities = self.controls.capabilities(window);
        layout.hit_rects.iter().find_map(|(control, hit)| {
            (hit.contains(point)
                && self.control_is_actionable(capabilities, *control)
                && is_wired(*control))
            .then_some(*control)
        })
    }

    fn control_is_actionable(
        &self,
        capabilities: Option<StandInControlCapabilities>,
        control: StandInControl,
    ) -> bool {
        capabilities.is_some_and(|capabilities| capabilities.availability(control).is_actionable())
    }

    fn drawn_control_list(&self, window: WindowId) -> Vec<StandInControl> {
        if self.controls.accessibility_denied {
            return Vec::new();
        }
        let capabilities = self.controls.capabilities(window);
        StandInControl::ALL
            .into_iter()
            .filter(|control| {
                capabilities
                    .map(|capabilities| capabilities.availability(*control).available)
                    // Capabilities are not known yet: draw the cluster with
                    // every button disabled rather than an empty band.
                    .unwrap_or(true)
            })
            .collect()
    }

    fn controls_presentation(&self, window: WindowId) -> StandInControlsPresentation {
        let capabilities = self.controls.capabilities(window);
        let controls = self
            .drawn_control_list(window)
            .into_iter()
            .map(|control| StandInControlState {
                control,
                enabled: self.control_is_actionable(capabilities, control) && is_wired(control),
            })
            .collect();
        StandInControlsPresentation {
            controls,
            hovered: (self.controls.hovered == Some(window))
                .then_some(self.controls.hovered_control)
                .flatten(),
            pressed: self
                .controls
                .pressed
                .filter(|pressed| pressed.window == window)
                .map(|pressed| pressed.control),
        }
    }

    pub(super) fn present_standin_controls(&mut self, window: WindowId) {
        if !self.controls.enabled() {
            return;
        }
        let presentation = self.controls_presentation(window);
        let visible = self.controls.hovered == Some(window);
        self.standins.set_controls_visible(window, visible);
        self.standins.present_controls(window, presentation);
    }

    /// Whether the WindowServer would hand a press at `point` to the stand-in.
    ///
    /// The decision is read from the WindowServer window order and bounds only.
    /// Reading it from the AX snapshot generation instead made it depend on a
    /// fact that is invalidated by exactly the window writes and Space events
    /// that precede a press, so "unreadable" was reported as "not topmost" and
    /// every control click was refused.
    ///
    /// A stand-in is masked only by a window that can own the press from a
    /// higher layer (or from the same layer, in front of it): another
    /// application's window, or another presented stand-in. See
    /// [`window_can_own_a_press`] for why Spool's click-through overlays never
    /// count.
    fn standin_control_z_order_ok(&mut self, window: WindowId, point: Point) -> bool {
        let Some(platform_window) = self.standins.standin_window_number(window) else {
            return false;
        };
        let windows = match self.desktop.window_hit_test_order() {
            Ok(windows) => {
                self.controls.reported_z_order_failures.remove(&window);
                windows
            }
            Err(error) => {
                // "Could not read" is not "not topmost". The press already
                // reached this stand-in through Spool's own hover and Space
                // facts, and refusing here would make a transient WindowServer
                // read failure look like another window covering the stand-in --
                // the defect this guard is here to avoid repeating. The action
                // still lands on the window the stand-in represents, so the
                // residual risk is a click the user aimed at a covering window.
                if self.controls.reported_z_order_failures.insert(window) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window.0.to_string());
                    fields.insert("reason".into(), error.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Notice,
                        "stand-in control z-order unreadable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
                return true;
            }
        };
        let Some(target_index) = windows
            .iter()
            .position(|candidate| candidate.id == platform_window && candidate.is_on_screen)
        else {
            // A readable inventory without the stand-in is evidence that the
            // WindowServer does not have it on screen at all, so it cannot own
            // the press.
            return false;
        };
        let target = &windows[target_index];
        let stand_ins = self
            .standins
            .presented_standins()
            .into_iter()
            .map(|(_, platform_window)| platform_window)
            .collect::<BTreeSet<_>>();
        let masked = windows.iter().enumerate().any(|(index, candidate)| {
            candidate.id != platform_window
                && window_can_own_a_press(candidate, point, target, &stand_ins)
                && window_is_above_target(candidate, index, target, target_index)
        });
        !masked
    }

    /// Read capabilities for presented stand-ins that have none yet, at most
    /// two per reconcile. This is the only place the AX capability read runs.
    pub(super) fn refresh_standin_control_capabilities(&mut self) {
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
        self.controls
            .capabilities
            .retain(|window, _| presented_set.contains(window));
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
        for window in presented {
            if reads >= 2 {
                break;
            }
            if self.controls.capabilities.contains_key(&window) {
                continue;
            }
            reads += 1;
            match self.desktop.control_capabilities(window) {
                Ok(Some(capabilities)) => {
                    self.controls.capabilities.insert(window, capabilities);
                    self.present_standin_controls(window);
                }
                Ok(None) => {}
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
    }

    /// A window fact arrived. Invalidate its capability cache and clear a
    /// grace period whose confirming fact has arrived.
    pub(super) fn on_standin_control_window_fact(&mut self, change: WindowFactChange) {
        let window = change.window_id();
        self.controls.capabilities.remove(&window);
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

    /// Expire grace periods that no fact confirmed. Called once per engine
    /// loop; this is not an extra timer, it rides the existing tick.
    pub(super) fn expire_standin_control_actions(&mut self) {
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

    fn clear_control_grace(&mut self, window: WindowId) {
        if self.controls.pending.remove(&window).is_some() {
            self.sync_control_grace();
            self.scheduler.mark_dirty(DirtyReason::ControlActionGrace);
        }
    }

    /// Publish the grace set to the stand-in host so it stops ordering the
    /// cover in front of the real window that reveal just raised.
    pub(super) fn sync_control_grace(&mut self) {
        let windows = self
            .controls
            .pending
            .keys()
            .copied()
            .collect::<BTreeSet<_>>();
        self.standins.set_control_grace(&windows);
    }

    /// A reveal write from the grace path itself must bypass the suppression
    /// wrapper; this is the low-level writer call.
    fn dispatch_standin_control(&mut self, window: WindowId, control: StandInControl) {
        let Some(capabilities) = self.controls.capabilities(window) else {
            return;
        };
        if !capabilities.availability(control).is_actionable() {
            return;
        }
        let action = match control {
            StandInControl::Close => StandInControlAction::Close,
            StandInControl::Minimize => StandInControlAction::Minimize,
            StandInControl::Fullscreen => StandInControlAction::Fullscreen,
        };
        self.controls.pending.insert(
            window,
            PendingControlAction {
                action,
                deadline: Instant::now() + control_grace_timeout(),
            },
        );
        self.sync_control_grace();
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
            if let Err(error) = self.writer.place_interactive(window, target) {
                self.report_control_write_error(window, control, "reveal", &error);
            }
        }
        if let Err(error) = self.writer.activate(window) {
            self.report_control_write_error(window, control, "activate", &error);
        }
        if control == StandInControl::Close {
            match self.writer.close(window) {
                Ok(()) => self.report_control_press(window, control),
                Err(error) => self.report_control_write_error(window, control, "press", &error),
            }
        }
    }

    /// Minimize the real window without revealing it. Some applications refuse
    /// `AXMinimized` until their application is active, so a refused write
    /// activates the window (no reveal, no place) through the shared Visible
    /// Space guard and retries exactly once.
    fn dispatch_minimize(&mut self, window: WindowId) {
        let control = StandInControl::Minimize;
        let result = match self.writer.minimize(window) {
            Ok(()) => Ok(()),
            // A platform refusal is the only failure worth an activation
            // retry; a vanished window or a denied Accessibility request
            // cannot be fixed by focusing it.
            Err(WindowWriteError::Platform(_)) => {
                if !self.activate_in_visible_space(window, ActivationSpaceOrigin::Pointer) {
                    self.report_control_action(
                        spool_domain::DiagnosticLevel::Error,
                        window,
                        control,
                        "activate",
                        "refused",
                        "the retrying activation was refused",
                    );
                    return;
                }
                self.writer
                    .minimize(window)
                    .map_err(|error| ("press", error))
            }
            Err(error) => Err(("press", error)),
        };
        match result {
            Ok(()) => self.report_control_press(window, control),
            Err((action, error)) => {
                self.report_control_write_error(window, control, action, &error)
            }
        }
    }

    fn report_control_press(&self, window: WindowId, control: StandInControl) {
        self.report_control_action(
            spool_domain::DiagnosticLevel::Notice,
            window,
            control,
            "press",
            "sent",
            "",
        );
    }

    fn report_control_write_error(
        &self,
        window: WindowId,
        control: StandInControl,
        action: &str,
        error: &WindowWriteError,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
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

    fn report_control_action(
        &self,
        level: spool_domain::DiagnosticLevel,
        window: WindowId,
        control: StandInControl,
        action: &str,
        outcome: &str,
        reason: &str,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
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

/// Writer wrapper that drops layout writes for windows under a control action
/// grace period. Every other window keeps its normal settled/interactive path.
pub(super) struct ControlGraceWriter<'a, W> {
    inner: &'a W,
    pending: &'a BTreeMap<WindowId, PendingControlAction>,
}

impl<'a, W> ControlGraceWriter<'a, W> {
    pub(super) fn new(inner: &'a W, pending: &'a BTreeMap<WindowId, PendingControlAction>) -> Self {
        Self { inner, pending }
    }
}

impl<W: WindowWriting> WindowWriting for ControlGraceWriter<'_, W> {
    fn place(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place(window_id, frame, clamping)
    }

    fn place_interactive(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_interactive(window_id, frame)
    }

    fn park(&self, window_id: WindowId, frame: spool_domain::Rect) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.park(window_id, frame)
    }

    fn park_interactive(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.park_interactive(window_id, frame)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.close(window_id)
    }
}

/// Whether `candidate` could take a pointer press at `point` instead of the
/// stand-in `target`.
///
/// Any window from another process can. A window of Spool's own process only
/// can when it is a presented stand-in: every other Spool window -- the
/// Floating interaction overlay and its decorations -- carries a private
/// WindowServer event shape, so its CoreGraphics bounds say nothing about
/// whether it owns a click. Counting those would refuse every control press on
/// a Space that has an overlay, which is most of them. The WindowServer also
/// skips fully transparent windows when it hit tests, so an invisible helper
/// window is not a blocker either.
fn window_can_own_a_press(
    candidate: &Window,
    point: Point,
    target: &Window,
    stand_ins: &BTreeSet<WindowId>,
) -> bool {
    if !candidate.is_on_screen {
        return false;
    }
    let Some(bounds) = candidate.cg_bounds else {
        return false;
    };
    if !contains_point(bounds, point) {
        return false;
    }
    if candidate
        .snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.alpha <= 0.0)
    {
        return false;
    }
    candidate.pid != target.pid || stand_ins.contains(&candidate.id)
}

/// Whether `candidate` sits in front of `target` in the window order.
///
/// The WindowServer level dominates stacking: a window at a higher level is
/// above every window at a lower one whatever the enumeration order says.
/// Within one level the CoreGraphics list is front to back, so an earlier entry
/// is above.
fn window_is_above_target(
    candidate: &Window,
    candidate_index: usize,
    target: &Window,
    target_index: usize,
) -> bool {
    match candidate.layer.raw().cmp(&target.layer.raw()) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Equal => candidate_index < target_index,
        std::cmp::Ordering::Less => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{ControlGraceWriter, PendingControlAction};
    use spool_domain::{Rect, StandInControlAction, WindowId, WindowWriteError, WindowWriting};
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct RecordingWriter {
        places: RefCell<Vec<WindowId>>,
        parks: RefCell<Vec<WindowId>>,
        closes: RefCell<Vec<WindowId>>,
    }

    impl WindowWriting for RecordingWriter {
        fn place(
            &self,
            window_id: WindowId,
            _frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            self.places.borrow_mut().push(window_id);
            Ok(())
        }
        fn park(&self, window_id: WindowId, _frame: Rect) -> Result<(), WindowWriteError> {
            self.parks.borrow_mut().push(window_id);
            Ok(())
        }
        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
            self.closes.borrow_mut().push(window_id);
            Ok(())
        }
    }

    #[test]
    fn the_grace_wrapper_drops_layout_writes_for_its_window_only() {
        let writer = RecordingWriter::default();
        let pending = std::collections::BTreeMap::from([(
            WindowId(1),
            PendingControlAction {
                action: StandInControlAction::Close,
                deadline: Instant::now() + Duration::from_secs(1),
            },
        )]);
        let grace = ControlGraceWriter::new(&writer, &pending);

        grace
            .place(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0), true)
            .unwrap();
        grace
            .place_interactive(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .park(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .park_interactive(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        assert!(writer.places.borrow().is_empty());
        assert!(writer.parks.borrow().is_empty());

        grace
            .place(WindowId(2), Rect::new(0.0, 0.0, 10.0, 10.0), true)
            .unwrap();
        grace
            .park(WindowId(2), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        assert_eq!(writer.places.borrow().as_slice(), &[WindowId(2)]);
        assert_eq!(writer.parks.borrow().as_slice(), &[WindowId(2)]);

        // Non-layout operations still reach the real writer, so the press and
        // any activation are never swallowed by the grace period.
        grace.close(WindowId(1)).unwrap();
        assert_eq!(writer.closes.borrow().as_slice(), &[WindowId(1)]);
    }
}
