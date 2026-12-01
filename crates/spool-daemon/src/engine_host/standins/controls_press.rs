use super::controls::{PressedControl, is_wired, menu_item_is_enabled};
use super::*;
use spool_domain::{
    Point, StandInControl, StandInControlCapabilities, StandInControlState,
    StandInControlsPresentation, contains_point, standin_control_cluster,
};
use std::collections::BTreeSet;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Record a MouseDown that landed on a visible, enabled control. Returns
    /// true when the press belongs to the cluster, in which case the caller
    /// must not fall through to the ordinary stand-in focus path.
    ///
    /// Menu rows are checked first; a click elsewhere while the menu is open
    /// closes it and continues down the ordinary path, exactly as a native
    /// menu dismisses and lets the click through.
    pub(in crate::engine_host) fn begin_standin_control_press(&mut self, point: Point) -> bool {
        if !self.controls.enabled() {
            return false;
        }
        if self.begin_standin_menu_press(point) {
            return true;
        }
        // Any click outside the menu dismisses it, even when it also lands on
        // a button; the click itself is not swallowed by the dismissal.
        if self.controls.menu.is_some() {
            self.close_standin_control_menu();
        }
        self.begin_standin_button_press(point)
    }

    pub(super) fn begin_standin_button_press(&mut self, point: Point) -> bool {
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

    pub(super) fn begin_standin_menu_press(&mut self, point: Point) -> bool {
        let Some((window, action)) = self.menu_item_at(point) else {
            return false;
        };
        self.controls.pressed_menu_item = Some(action);
        self.present_standin_control_menu(window);
        true
    }

    /// Mouse motion while a control is held. Leaving the hit rect cancels the
    /// press, exactly like a native button. Returns whether a press was active
    /// so the caller can skip other pointer work.
    pub(in crate::engine_host) fn update_standin_control_drag(&mut self, point: Point) -> bool {
        if let Some(pressed_action) = self.controls.pressed_menu_item {
            let still_inside =
                self.menu_item_at(point).map(|(_, action)| action) == Some(pressed_action);
            if !still_inside {
                self.controls.pressed_menu_item = None;
                if let Some(window) = self.controls.menu.as_ref().map(|menu| menu.window) {
                    self.present_standin_control_menu(window);
                }
            }
            return true;
        }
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

    /// MouseUp on a menu row. The action dispatches only when the release is
    /// still on the same enabled row.
    pub(super) fn finish_standin_menu_press(&mut self, point: Point) -> bool {
        let Some(menu_window) = self.controls.menu.as_ref().map(|menu| menu.window) else {
            self.controls.pressed_menu_item = None;
            return false;
        };
        let Some(pressed_action) = self.controls.pressed_menu_item.take() else {
            return false;
        };
        self.present_standin_control_menu(menu_window);
        if self.menu_item_at(point) != Some((menu_window, pressed_action)) {
            return true;
        }
        let Some(item) = self
            .controls
            .menu
            .as_ref()
            .and_then(|menu| menu.items.iter().find(|item| item.action == pressed_action))
            .copied()
        else {
            return true;
        };
        if !menu_item_is_enabled(self.controls.capabilities(menu_window), item) {
            return true;
        }
        // Same Visible Space rule as a button press: a stand-in the pointer is
        // not really looking at cannot steal the action. The refusal path is
        // the existing activation refusal, so the diagnostic category and
        // wording stay shared.
        if !self.standin_control_space_allows(menu_window, point) {
            return true;
        }
        self.dispatch_standin_control(menu_window, item.action.control());
        true
    }

    /// The activation Space rule applied to a control action. Reads the display
    /// inventory (never Accessibility) and reports the existing activation
    /// refusal when the stand-in is outside the pointer's Visible Space.
    pub(super) fn standin_control_space_allows(&mut self, window: WindowId, point: Point) -> bool {
        let Ok(displays) = self.desktop.displays() else {
            return false;
        };
        self.stand_in_is_in_pointer_space(window, point, &displays)
    }

    /// MouseUp on a control. Dispatch only when the pointer is still on the
    /// same hit rect and the stand-in is really the topmost WindowServer
    /// window under the pointer.
    pub(in crate::engine_host) fn finish_standin_control_press(&mut self, point: Point) -> bool {
        if self.finish_standin_menu_press(point) {
            return true;
        }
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
        if !self.standin_control_space_allows(pressed.window, point) {
            return true;
        }
        self.dispatch_standin_control(pressed.window, pressed.control);
        true
    }

    /// The control under `point` that the engine would act on: present,
    /// enabled, and wired. Disabled and missing controls never intercept.
    pub(super) fn standin_control_at(
        &self,
        point: Point,
        window: WindowId,
    ) -> Option<StandInControl> {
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

    pub(super) fn control_is_actionable(
        &self,
        capabilities: Option<StandInControlCapabilities>,
        control: StandInControl,
    ) -> bool {
        capabilities.is_some_and(|capabilities| capabilities.availability(control).is_actionable())
    }

    pub(super) fn drawn_control_list(&self, window: WindowId) -> Vec<StandInControl> {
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

    pub(super) fn controls_presentation(&self, window: WindowId) -> StandInControlsPresentation {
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

    pub(in crate::engine_host) fn present_standin_controls(&mut self, window: WindowId) {
        if !self.controls.enabled() {
            return;
        }
        let visible =
            self.controls.hovered == Some(window) || self.controls.menu_is_open_for(window);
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
    /// [`window_can_own_a_press`] for why Spool's click-through overlays never
    /// count and [`window_is_above_target`] for the ordering rule.
    pub(super) fn standin_control_z_order_ok(&mut self, window: WindowId, point: Point) -> bool {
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
                spool_domain::DiagnosticLevel::Notice,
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
/// Within one level the list is front to back, so an earlier entry is above.
/// That index comparison is only meaningful because
/// [`spool_domain::WindowReading::window_hit_test_order`] is the on-screen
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
