//! Capability refresh, diagnostics, hiding and z-order guard for stand-in controls.

use super::controls::*;
use super::host::StandInHost;
use slat_core::{LogicalWindowId, Point, SpaceId, WindowId};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DisplayInfo, ReadError, StandInControl, StandInControlAction,
    Window, contains_point,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

impl StandInHost {
    pub fn refresh_controls_capabilities(&mut self, focused: Option<LogicalWindowId>) -> bool {
        if !self.controls.enabled() {
            return false;
        }
        let presented: Vec<LogicalWindowId> = self.presented_all().map(|s| s.logical).collect();
        let presented_set: BTreeSet<_> = presented.iter().copied().collect();
        if self
            .controls
            .hovered
            .is_some_and(|window| !presented_set.contains(&window))
        {
            self.hide_controls();
        }
        self.controls
            .capabilities
            .retain(|window, _| presented_set.contains(window));
        self.controls
            .stale_capabilities
            .retain(|window| presented_set.contains(window));
        self.controls
            .reported_read_failures
            .retain(|window| presented_set.contains(window));
        self.controls
            .reported_z_order_failures
            .retain(|window| presented_set.contains(window));
        let mut reads = 0;
        let mut deferred = false;
        for window in presented {
            let known = self.controls.capabilities.contains_key(&window);
            let stale = self.controls.stale_capabilities.contains(&window);
            if known && !stale {
                continue;
            }
            if reads >= MAX_CAPABILITY_READS_PER_RECONCILE {
                deferred |= !known && !self.controls.reported_read_failures.contains(&window);
                continue;
            }
            reads += 1;
            self.read_control_capabilities(window, focused);
        }
        deferred && !self.controls.accessibility_denied
    }

    pub fn refresh_hovered_capabilities(&mut self, focused: Option<LogicalWindowId>) -> bool {
        if !self.controls.enabled() || self.controls.accessibility_denied {
            return false;
        }
        let Some(window) = self.controls.hovered else {
            return false;
        };
        if self.controls.knows_capabilities(window) || self.presented(window).is_none() {
            return false;
        }
        self.read_control_capabilities(window, focused);
        false
    }

    pub(super) fn read_control_capabilities(
        &mut self,
        window: LogicalWindowId,
        focused: Option<LogicalWindowId>,
    ) {
        let Some(surface) = self.surface_for(window) else {
            return;
        };
        match self.window_reading.control_capabilities(surface) {
            Ok(Some(capabilities)) => {
                self.controls.capabilities.insert(window, capabilities);
                self.controls.stale_capabilities.remove(&window);
                self.present_controls_cluster(window, focused);
            }
            Ok(None) => {
                self.controls.capabilities.remove(&window);
                self.controls.stale_capabilities.remove(&window);
            }
            Err(error @ ReadError::AccessibilityDenied) => {
                self.controls.accessibility_denied = true;
                self.hide_controls();
                if !self.controls.reported_accessibility_denied {
                    self.controls.reported_accessibility_denied = true;
                    let mut fields = BTreeMap::new();
                    fields.insert("reason".into(), error.to_string());
                    self.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Error,
                        "stand-in control capabilities unavailable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
            Err(error) => {
                if self.controls.reported_read_failures.insert(window) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), surface.0.to_string());
                    fields.insert("reason".into(), error.to_string());
                    self.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Info,
                        "stand-in control capabilities unreadable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
    }

    pub fn on_control_window_fact(
        &mut self,
        logical: LogicalWindowId,
        vanished: bool,
        focused: Option<LogicalWindowId>,
    ) {
        if vanished {
            self.controls.capabilities.remove(&logical);
            self.controls.stale_capabilities.remove(&logical);
            if self.controls.hovered == Some(logical) {
                self.hide_controls();
            }
        } else {
            self.controls.mark_capabilities_stale(logical);
        }
        self.present_controls_cluster(logical, focused);
    }

    pub fn hide_controls(&mut self) {
        self.controls.hovered_control = None;
        self.controls.pressed = None;
        let mut windows: Vec<LogicalWindowId> = self.presented_all().map(|s| s.logical).collect();
        if let Some(hovered) = self.controls.hovered.take() {
            windows.push(hovered);
        }
        for window in windows {
            self.presenter.set_controls_visible(window, false);
        }
    }

    pub fn clear_controls(&mut self) {
        self.hide_controls();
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

    pub fn reset_controls(&mut self) {
        self.clear_controls();
        self.controls.capabilities.clear();
        self.controls.stale_capabilities.clear();
    }

    pub(super) fn report_control_diagnostic(
        &self,
        window: LogicalWindowId,
        control: StandInControl,
        outcome: &str,
        reason: &str,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
        fields.insert("control".into(), control.as_str().into());
        fields.insert("outcome".into(), outcome.into());
        if !reason.is_empty() {
            fields.insert("reason".into(), reason.into());
        }
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "stand-in control action",
            fields,
            BTreeMap::new(),
        ));
    }

    pub(super) fn visible_space_under_pointer(&self, point: Point) -> Option<SpaceId> {
        let displays: Vec<DisplayInfo> = self.display_reading.displays().unwrap_or_default();
        displays
            .iter()
            .find(|display| display.frame.contains(point))
            .and_then(|display| display.current_space)
            .or_else(|| self.display_reading.active_space().ok().flatten())
    }

    pub(super) fn stand_in_in_pointer_space_quiet(
        &self,
        window: LogicalWindowId,
        point: Point,
    ) -> bool {
        let Some(space) = self.visible_space_under_pointer(point) else {
            return false;
        };
        let Some(surface) = self.surface_for(window) else {
            return false;
        };
        matches!(
            self.display_reading.spaces_of_window(surface),
            Ok(Some(spaces)) if spaces.contains(&space)
        )
    }

    pub(super) fn standin_control_space_allows(
        &mut self,
        window: LogicalWindowId,
        point: Point,
    ) -> bool {
        let Ok(displays) = self.display_reading.displays() else {
            return false;
        };
        let Some(space) = displays
            .iter()
            .find(|display| display.frame.contains(point))
            .and_then(|display| display.current_space)
            .or_else(|| self.display_reading.active_space().ok().flatten())
        else {
            return false;
        };
        let Some(surface) = self.surface_for(window) else {
            return false;
        };
        self.display_reading
            .spaces_of_window(surface)
            .ok()
            .flatten()
            .is_some_and(|spaces| spaces.contains(&space))
    }

    pub(super) fn standin_control_z_order_ok(
        &mut self,
        window: LogicalWindowId,
        point: Point,
    ) -> bool {
        let Some(platform_window) = self.presented(window).and_then(|s| s.platform_window) else {
            return false;
        };
        let windows = match self.window_reading.window_hit_test_order() {
            Ok(windows) => {
                self.controls.reported_z_order_failures.remove(&window);
                windows
            }
            Err(error) => {
                if self.controls.reported_z_order_failures.insert(window) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), self.window_label(window));
                    fields.insert("reason".into(), error.to_string());
                    self.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Notice,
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
            return false;
        };
        let target = &windows[target_index];
        let stand_ins: BTreeSet<WindowId> = self
            .presented_all()
            .filter_map(|presented| presented.platform_window)
            .collect();
        let Some(visible_space) = self.visible_space_under_pointer(point) else {
            self.report_z_order_space_unreadable(
                platform_window,
                "the pointer's Visible Space is unreadable",
            );
            return true;
        };
        self.controls
            .reported_z_order_space_failures
            .remove(&platform_window);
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

    pub(super) fn window_masks_in_visible_space(
        &mut self,
        candidate: WindowId,
        visible_space: SpaceId,
    ) -> bool {
        match self.display_reading.spaces_of_window(candidate) {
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
            self.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "stand-in control z-order Space unreadable",
                fields,
                BTreeMap::new(),
            ));
        }
    }

    pub fn finish_control_press_at(
        &mut self,
        point: Point,
        focused: Option<LogicalWindowId>,
        _now: Instant,
    ) -> Option<(LogicalWindowId, StandInControlAction)> {
        self.finish_control_press(point, focused)
    }
}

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
    use super::*;
    use crate::presentation_specs::StandInControlsPresentationSpec;
    use crate::standin_controls::layout::standin_control_cluster;
    use slat_platform_api::StandInHostPort;
    use slat_platform_api::legacy::{
        ControlAvailability, StandInContent, StandInControlCapabilities, StandInPresenter,
    };

    struct Recorder;
    impl StandInPresenter for Recorder {
        fn present(
            &mut self,
            _stand_in: LogicalWindowId,
            _rect: slat_core::Rect,
            _content: StandInContent,
        ) {
        }
        fn dismiss(&mut self, _stand_in: LogicalWindowId) {}
    }

    pub(super) fn capabilities() -> StandInControlCapabilities {
        StandInControlCapabilities {
            close: ControlAvailability::available(),
            minimize: ControlAvailability::available(),
            fullscreen: ControlAvailability::available(),
            is_full_screen: false,
        }
    }

    #[test]
    pub(super) fn configured_host_owns_capabilities_hit_and_visibility_state() {
        let mut host = StandInHost::for_test(Recorder);
        host.configure_controls(StandInControlsPresentationSpec::default());
        assert!(host.controls_enabled());
        let window = LogicalWindowId(7);
        let rect = slat_core::Rect::new(100.0, 100.0, 300.0, 200.0);
        StandInPresenter::present(&mut host, window, rect, StandInContent::Snapshot(None));
        host.controls.capabilities.insert(window, capabilities());
        let layout = standin_control_cluster(rect, &StandInControl::ALL, &host.controls.spec)
            .expect("default controls cluster");
        let hit = layout
            .hit_rect(StandInControl::Close)
            .expect("close hit rect");
        let point = Point::new(
            hit.origin.x + hit.size.width / 2.0,
            hit.origin.y + hit.size.height / 2.0,
        );
        let close = host.standin_control_at(point, window);
        assert_eq!(close, Some(StandInControl::Close));
        let presentation = host.controls_presentation(window, Some(window));
        assert!(presentation.focused);
        assert_eq!(presentation.controls.len(), 3);
        host.hide_controls();
        assert!(!host.controls_pressed());
        host.set_controls_enabled(false);
        assert!(!host.controls_enabled());
    }
}
