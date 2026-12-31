use super::controls::{PressedControl, is_wired};
use super::*;
use slat_domain::{
    Point, StandInControl, StandInControlCapabilities, StandInControlState,
    StandInControlsPresentation, contains_point, standin_control_cluster,
};
use std::collections::BTreeSet;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Record a MouseDown that landed on a visible, enabled control. Returns
    /// true when the press belongs to the cluster, in which case the caller
    /// must not fall through to the ordinary stand-in focus path.
    pub(in crate::engine_host) fn begin_standin_control_press(&mut self, point: Point) -> bool {
        if !self.controls.enabled() {
            return false;
        }
        self.begin_standin_button_press(point)
    }

    pub(super) fn begin_standin_button_press(&mut self, point: Point) -> bool {
        let Some(window) = self.controls.hovered else {
            return false;
        };
        if self.standins.hit_test(point) != Some(window) {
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
    pub(in crate::engine_host) fn update_standin_control_drag(&mut self, point: Point) -> bool {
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

    /// The activation Space rule applied to a control action. Reads the display
    /// inventory (never Accessibility) and reports the existing activation
    /// refusal when the stand-in is outside the pointer's Visible Space.
    pub(super) fn standin_control_space_allows(
        &mut self,
        window: LogicalWindowId,
        point: Point,
    ) -> bool {
        let Ok(displays) = self.desktop.displays() else {
            return false;
        };
        self.stand_in_is_in_pointer_space(window, point, &displays)
    }

    /// MouseUp on a control. Dispatch only when the pointer is still on the
    /// same hit rect and the stand-in is really the topmost WindowServer
    /// window under the pointer.
    #[cfg(test)]
    pub(in crate::engine_host) fn finish_standin_control_press(&mut self, point: Point) -> bool {
        self.finish_standin_control_press_at(point, Instant::now())
    }

    pub(in crate::engine_host) fn finish_standin_control_press_at(
        &mut self,
        point: Point,
        now: Instant,
    ) -> bool {
        let Some(pressed) = self.controls.pressed.take() else {
            return false;
        };
        self.present_standin_controls(pressed.window);
        let same = self.standins.hit_test(point) == Some(pressed.window)
            && self.standin_control_at(point, pressed.window) == Some(pressed.control);
        if !same {
            return true;
        }
        if !self.standin_control_z_order_ok(pressed.window, point) {
            self.report_control_action(
                slat_domain::DiagnosticLevel::Notice,
                pressed.window,
                pressed.control,
                "dispatch",
                "refused",
                "the stand-in is not the topmost window under the pointer",
            );
            return true;
        }
        if !self.standin_control_space_allows(pressed.window, point) {
            return true;
        }
        self.dispatch_standin_control(pressed.window, pressed.control, now);
        true
    }

    /// The control under `point` that the engine would act on: present,
    /// enabled, and wired. Disabled and missing controls never intercept.
    pub(super) fn standin_control_at(
        &self,
        point: Point,
        window: LogicalWindowId,
    ) -> Option<StandInControl> {
        let rect = self.standins.presented(window)?.rect;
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

    pub(super) fn control_is_actionable(
        &self,
        capabilities: Option<StandInControlCapabilities>,
        control: StandInControl,
    ) -> bool {
        capabilities.is_some_and(|capabilities| capabilities.availability(control).is_actionable())
    }

    pub(super) fn drawn_control_list(&self, window: LogicalWindowId) -> Vec<StandInControl> {
        if self.controls.accessibility_denied {
            return Vec::new();
        }
        let capabilities = self.controls.capabilities(window);
        StandInControl::ALL
            .into_iter()
            .filter(|control| {
                capabilities
                    .map(|capabilities| capabilities.availability(*control).available)
                    // No read has landed for this window. The cluster is
                    // withheld until one does, so this only keeps the button
                    // geometry complete for a caller that asks anyway.
                    .unwrap_or(true)
            })
            .collect()
    }

    pub(super) fn controls_presentation(
        &self,
        window: LogicalWindowId,
    ) -> StandInControlsPresentation {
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
            focused: self.focus_event() == Some(window),
        }
    }

    pub(in crate::engine_host) fn present_standin_controls(&mut self, window: LogicalWindowId) {
        if !self.controls.enabled() {
            return;
        }
        // A stand-in shows its cluster and title band while the pointer is
        // over it, or while it represents the focused window. Every other
        // state is fully hidden: the resting stand-in just shows its snapshot.
        let visible = self.controls.hovered == Some(window) || self.focus_event() == Some(window);
        if visible
            && !self.controls.knows_capabilities(window)
            && !self.controls.accessibility_denied
        {
            // No capability read has landed for this window. Drawing now would
            // paint every button disabled until the read completes, so the
            // cluster stays hidden and the read reveals it live.
            self.standins.set_controls_visible(window, false);
            return;
        }
        let presentation = self.controls_presentation(window);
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
    /// application's window, or another presented stand-in, **on the same
    /// Visible Space**. The on-screen list is not Space-scoped, so a window
    /// that does not cover the pointer, or that lives on another Space, is
    /// never a blocker however early it appears in the list. See
    /// [`window_can_own_a_press`] for why Slat's click-through overlays never
    /// count and [`window_is_above_target`] for the ordering rule.
    pub(super) fn standin_control_z_order_ok(
        &mut self,
        window: LogicalWindowId,
        point: Point,
    ) -> bool {
        let Some(platform_window) = self
            .standins
            .presented(window)
            .and_then(|s| s.platform_window)
        else {
            return false;
        };
        let windows = match self.desktop.window_hit_test_order() {
            Ok(windows) => {
                self.controls.reported_z_order_failures.remove(&window);
                windows
            }
            Err(error) => {
                // "Could not read" is not "not topmost". The press already
                // reached this stand-in through Slat's own hover and Space
                // facts, and refusing here would make a transient WindowServer
                // read failure look like another window covering the stand-in --
                // the defect this guard is here to avoid repeating. The action
                // still lands on the window the stand-in represents, so the
                // residual risk is a click the user aimed at a covering window.
                if self.controls.reported_z_order_failures.insert(window) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), self.window_label(window).to_string());
                    fields.insert("reason".into(), error.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        slat_domain::DiagnosticLevel::Notice,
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
            .presented_all()
            .filter_map(|presented| presented.platform_window)
            .collect::<BTreeSet<_>>();
        // The on-screen list is not Space-scoped: it also holds windows that
        // belong to other Spaces at their own stacking positions. A window can
        // take this press only when it is on the same Visible Space the user is
        // looking at, so a window they cannot see never refuses a control they
        // pressed on the stand-in.
        let Some(visible_space) = self.z_order_visible_space(point) else {
            // "Could not read" is not "covered", exactly like the order read
            // above: fail open and diagnose once per window.
            self.report_z_order_space_unreadable(
                platform_window,
                "the pointer's Visible Space is unreadable",
            );
            return true;
        };
        // The Space resolved: a later failure of the same window's read is a
        // new fact worth diagnosing.
        self.controls
            .reported_z_order_space_failures
            .remove(&platform_window);
        // A candidate that left the list cannot be asked about again; forget
        // its diagnosis so the set stays bounded by the live inventory.
        self.controls
            .reported_z_order_space_failures
            .retain(|candidate| windows.iter().any(|entry| entry.id == *candidate));
        let masked = windows.iter().enumerate().any(|(index, candidate)| {
            candidate.id != platform_window
                && window_can_own_a_press(candidate, point, target, &stand_ins)
                && window_is_above_target(candidate, index, target, target_index)
                && self.window_masks_in_visible_space(candidate.id, visible_space)
        });
        !masked
    }

    /// The Space the pointer -- and therefore the pressed stand-in -- is being
    /// looked at in: the pointer display's current Space, with the system
    /// active Space as the fallback, the same rule activation uses.
    pub(super) fn z_order_visible_space(&self, point: Point) -> Option<SpaceId> {
        let displays = self.desktop.displays().unwrap_or_default();
        self.visible_space_under_pointer(point, &displays)
    }

    /// Whether a candidate window can take the press on the Visible Space.
    ///
    /// Reads the candidate's live Space membership. Membership that cannot be
    /// read is never evidence that the window covers the pointer -- refusing on
    /// it would repeat the "unreadable is not covered" defect -- so the
    /// candidate fails open and the decision is diagnosed once per window.
    pub(super) fn window_masks_in_visible_space(
        &mut self,
        candidate: WindowId,
        visible_space: SpaceId,
    ) -> bool {
        match self.desktop.spaces_of_window(candidate) {
            Ok(Some(spaces)) if !spaces.is_empty() => {
                self.controls
                    .reported_z_order_space_failures
                    .remove(&candidate);
                spaces.contains(&visible_space)
            }
            Ok(_) => {
                self.report_z_order_space_unreadable(
                    candidate,
                    "the desktop read returned no Space",
                );
                false
            }
            Err(error) => {
                self.report_z_order_space_unreadable(candidate, &error.to_string());
                false
            }
        }
    }

    pub(super) fn report_z_order_space_unreadable(&mut self, candidate: WindowId, reason: &str) {
        if self
            .controls
            .reported_z_order_space_failures
            .insert(candidate)
        {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), candidate.0.to_string());
            fields.insert("reason".into(), reason.into());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                slat_domain::DiagnosticLevel::Notice,
                "stand-in control z-order Space unreadable",
                fields,
                BTreeMap::new(),
            ));
        }
    }
}

/// Whether `candidate` could take a pointer press at `point` instead of the
/// stand-in `target`.
///
/// Any window from another process can. A window of Slat's own process only
/// can when it is a presented stand-in: every other Slat window -- the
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
/// Within one level the list is front to back, so an earlier entry is above.
/// That index comparison is only meaningful because
/// [`slat_domain::WindowReading::window_hit_test_order`] is the on-screen
/// enumeration, the one CoreGraphics keeps in front-to-back order; filtering a
/// full inventory would leave the indices unordered.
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
