//! Stand-in controls owned by the implementation package's `StandInHost`.
//!
//! The host owns the control state, capability cache, hit testing, z-order
//! guard and visibility derivation. The daemon only receives semantic
//! `ControlAction` results and keeps the writer/grace confirmation chain.

use super::host::StandInHost;
use crate::presentation_specs::StandInControlsPresentationSpec;
use crate::standin_controls::layout::standin_control_cluster;
use slat_core::{LogicalWindowId, Point, WindowId};
use slat_platform_api::legacy::{
    StandInControl, StandInControlAction, StandInControlCapabilities, StandInControlState,
    StandInControlsPresentation,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub(super) const MAX_CAPABILITY_READS_PER_RECONCILE: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PressedControl {
    pub(super) window: LogicalWindowId,
    pub(super) control: StandInControl,
}

pub(super) struct StandInControlsState {
    pub(super) spec: StandInControlsPresentationSpec,
    pub(super) hovered: Option<LogicalWindowId>,
    pub(super) hovered_control: Option<StandInControl>,
    pub(super) pressed: Option<PressedControl>,
    pub(super) capabilities: BTreeMap<LogicalWindowId, StandInControlCapabilities>,
    pub(super) stale_capabilities: BTreeSet<LogicalWindowId>,
    pub(super) reported_read_failures: BTreeSet<LogicalWindowId>,
    pub(super) reported_z_order_failures: BTreeSet<LogicalWindowId>,
    pub(super) reported_z_order_space_failures: BTreeSet<WindowId>,
    pub(super) reported_accessibility_denied: bool,
    pub(super) accessibility_denied: bool,
    pub(super) pending_actions: VecDeque<(LogicalWindowId, StandInControlAction)>,
}

impl StandInControlsState {
    pub(super) fn new(spec: StandInControlsPresentationSpec) -> Self {
        Self {
            spec,
            hovered: None,
            hovered_control: None,
            pressed: None,
            capabilities: BTreeMap::new(),
            stale_capabilities: BTreeSet::new(),
            reported_read_failures: BTreeSet::new(),
            reported_z_order_failures: BTreeSet::new(),
            reported_z_order_space_failures: BTreeSet::new(),
            reported_accessibility_denied: false,
            accessibility_denied: false,
            pending_actions: VecDeque::new(),
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.spec.enabled
    }

    pub(super) fn knows_capabilities(&self, window: LogicalWindowId) -> bool {
        self.capabilities.contains_key(&window)
    }

    pub(super) fn mark_capabilities_stale(&mut self, window: LogicalWindowId) {
        if self.capabilities.contains_key(&window) {
            self.stale_capabilities.insert(window);
        }
    }
}

pub(super) fn is_wired(control: StandInControl) -> bool {
    matches!(
        control,
        StandInControl::Close | StandInControl::Minimize | StandInControl::Fullscreen
    )
}

impl StandInHost {
    pub fn configure_controls(&mut self, spec: StandInControlsPresentationSpec) {
        self.controls = StandInControlsState::new(spec);
    }

    pub fn controls_enabled(&self) -> bool {
        self.controls.enabled()
    }

    pub fn controls_pressed(&self) -> bool {
        self.controls.pressed.is_some()
    }

    pub fn control_capabilities(
        &self,
        window: LogicalWindowId,
    ) -> Option<StandInControlCapabilities> {
        self.controls.capabilities.get(&window).copied()
    }

    pub(super) fn drawn_control_list(&self, window: LogicalWindowId) -> Vec<StandInControl> {
        if self.controls.accessibility_denied {
            return Vec::new();
        }
        let capabilities = self.controls.capabilities.get(&window).copied();
        StandInControl::ALL
            .into_iter()
            .filter(|control| {
                capabilities
                    .map(|capabilities| capabilities.availability(*control).available)
                    .unwrap_or(true)
            })
            .collect()
    }

    pub fn standin_control_at(
        &self,
        point: Point,
        window: LogicalWindowId,
    ) -> Option<StandInControl> {
        let rect = self.presented(window)?.rect;
        let controls = self.drawn_control_list(window);
        let layout = standin_control_cluster(rect, &controls, &self.controls.spec)?;
        let capabilities = self.controls.capabilities.get(&window).copied();
        layout.hit_rects.iter().find_map(|(control, hit)| {
            (hit.contains(point)
                && capabilities.is_some_and(|capabilities| {
                    capabilities.availability(*control).is_actionable()
                })
                && is_wired(*control))
            .then_some(*control)
        })
    }

    pub fn controls_presentation(
        &self,
        window: LogicalWindowId,
        focused: Option<LogicalWindowId>,
    ) -> StandInControlsPresentation {
        let capabilities = self.controls.capabilities.get(&window).copied();
        let controls = self
            .drawn_control_list(window)
            .into_iter()
            .map(|control| StandInControlState {
                control,
                enabled: capabilities
                    .is_some_and(|capabilities| capabilities.availability(control).is_actionable())
                    && is_wired(control),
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
            focused: focused == Some(window),
        }
    }

    pub fn present_controls_cluster(
        &mut self,
        window: LogicalWindowId,
        focused: Option<LogicalWindowId>,
    ) {
        if !self.controls.enabled() {
            return;
        }
        let visible = self.controls.hovered == Some(window) || focused == Some(window);
        if visible
            && !self.controls.knows_capabilities(window)
            && !self.controls.accessibility_denied
        {
            self.presenter.set_controls_visible(window, false);
            return;
        }
        let presentation = self.controls_presentation(window, focused);
        self.presenter.set_controls_visible(window, visible);
        self.presenter.present_controls(window, presentation);
    }

    pub fn refresh_controls_visibility(&mut self, focused: Option<LogicalWindowId>) {
        if !self.controls.enabled() {
            return;
        }
        let windows: Vec<LogicalWindowId> = self.presented_all().map(|s| s.logical).collect();
        for window in windows {
            self.present_controls_cluster(window, focused);
        }
    }

    pub fn update_control_hover(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        if !self.controls.enabled() {
            return false;
        }
        let Some(window) = self.hit_test(point) else {
            self.clear_control_hover(focused);
            return false;
        };
        if !self.stand_in_in_pointer_space_quiet(window, point) {
            self.clear_control_hover(focused);
            return false;
        }
        let mut pending_capability = false;
        if self.controls.hovered != Some(window) {
            if let Some(previous) = self.controls.hovered.replace(window) {
                self.present_controls_cluster(previous, focused);
            }
            self.present_controls_cluster(window, focused);
            if !self.controls.knows_capabilities(window) {
                pending_capability = true;
            }
        }
        let hovered_control = self.standin_control_at(point, window);
        if self.controls.hovered_control != hovered_control {
            self.controls.hovered_control = hovered_control;
            self.present_controls_cluster(window, focused);
        }
        pending_capability
    }

    pub fn clear_control_hover(&mut self, focused: Option<LogicalWindowId>) {
        self.controls.hovered_control = None;
        self.controls.pressed = None;
        if let Some(previous) = self.controls.hovered.take() {
            self.present_controls_cluster(previous, focused);
        }
    }

    pub fn begin_control_press(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        if !self.controls.enabled() {
            return false;
        }
        let Some(window) = self.controls.hovered else {
            return false;
        };
        if self.hit_test(point) != Some(window) {
            return false;
        }
        if self.parking_leases.suppresses_present(window) {
            return false;
        }
        let Some(control) = self.standin_control_at(point, window) else {
            return false;
        };
        self.controls.pressed = Some(PressedControl { window, control });
        self.controls.hovered_control = Some(control);
        self.present_controls_cluster(window, focused);
        true
    }

    pub fn update_control_drag(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        let Some(pressed) = self.controls.pressed else {
            return false;
        };
        if self.controls.hovered != Some(pressed.window) {
            return false;
        }
        if self.standin_control_at(point, pressed.window) != Some(pressed.control) {
            self.controls.pressed = None;
            self.present_controls_cluster(pressed.window, focused);
        }
        true
    }

    pub fn finish_control_press(
        &mut self,
        point: Point,
        focused: Option<LogicalWindowId>,
    ) -> Option<(LogicalWindowId, StandInControlAction)> {
        let pressed = self.controls.pressed.take()?;
        self.present_controls_cluster(pressed.window, focused);
        let same = self.hit_test(point) == Some(pressed.window)
            && self.standin_control_at(point, pressed.window) == Some(pressed.control);
        if !same {
            return None;
        }
        if !self.standin_control_z_order_ok(pressed.window, point) {
            self.report_control_diagnostic(
                pressed.window,
                pressed.control,
                "refused",
                "the stand-in is not the topmost window under the pointer",
            );
            return None;
        }
        if !self.standin_control_space_allows(pressed.window, point) {
            return None;
        }
        let action = match pressed.control {
            StandInControl::Close => StandInControlAction::Close,
            StandInControl::Minimize => StandInControlAction::Minimize,
            StandInControl::Fullscreen => StandInControlAction::Fullscreen,
        };
        self.controls
            .pending_actions
            .push_back((pressed.window, action));
        Some((pressed.window, action))
    }

    pub fn take_control_actions(&mut self) -> Vec<(LogicalWindowId, StandInControlAction)> {
        self.controls.pending_actions.drain(..).collect()
    }
}
