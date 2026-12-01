use super::panel::UnderlayPanel;
use super::plan::{HandlePlan, UnderlayPlan, panel_frame};
use super::presenter::SystemUnderlay;
use super::types::UnderlayError;
use crate::overlay::{AffinityVerdict, window_spaces};
use crate::presentation;
use spool_domain::{
    BackdropSurface, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, SpaceId,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

impl SystemUnderlay {
    pub(super) fn store_bands(&mut self, space: SpaceId, surfaces: &[BackdropSurface]) {
        let mut plan = UnderlayPlan::default();
        plan.replace(&self.presentation, surfaces);
        if plan.is_empty() {
            self.plans.remove(&space);
        } else {
            self.plans.insert(space, plan);
        }
    }

    /// Rebuild one Space's panel from the desired state.
    pub(super) fn refresh(&mut self, space: SpaceId, visible: Option<BTreeSet<SpaceId>>) {
        let now = Instant::now();
        for (known, affinity) in self.affinity.iter_mut() {
            affinity.observe(visible.as_ref().map(|spaces| spaces.contains(known)));
        }
        let plan = self.plans.get(&space).cloned().unwrap_or_default();
        // Without the private input shape the handle members do not exist:
        // the panel draws bands only and its frame ignores handle rectangles.
        let handles = if self.effective_handles() {
            self.handles.get(&space).cloned().unwrap_or_default()
        } else {
            HandlePlan::default()
        };
        let Some(frame) = panel_frame(&plan, &handles) else {
            // Nothing to draw: hide the panel but keep the window resident.
            self.clear_active_panel(space);
            return;
        };
        if !self.panels.contains_key(&space) {
            let space_visible = visible.as_ref().map(|spaces| spaces.contains(&space));
            let affinity = self.affinity.entry(space).or_default();
            affinity.observe(space_visible);
            if affinity.is_abandoned() && !affinity.abandon_retry_due(now) {
                // Every binding attempt landed on another Space; leave the
                // panel absent instead of creating windows that must not draw.
                return;
            }
            let level = presentation::window_level(self.presentation.focus.window_level);
            let behavior = presentation::behavior(self.presentation.collection_behavior);
            match UnderlayPanel::new(
                self.marker,
                frame,
                level,
                behavior,
                self.effective_handles(),
            ) {
                Ok(panel) => {
                    self.panels.insert(space, panel);
                }
                Err(error) => {
                    self.last_error = Some(error);
                    return;
                }
            }
        }
        let enabled = self.effective_handles();
        let interaction = self.interaction_presentation;
        let result = self
            .panels
            .get_mut(&space)
            .expect("the panel was just created")
            .apply(&plan, &handles, interaction, enabled);
        match result {
            Ok(()) => {}
            Err(UnderlayError::Shape(error)) => {
                self.fail_handles(error);
            }
            Err(UnderlayError::Layer(error)) => {
                self.last_error = Some(error);
            }
        }
        let space_visible = visible.as_ref().map(|spaces| spaces.contains(&space));
        if self.apply_affinity(space, space_visible, now) {
            if let Some(panel) = self.panels.remove(&space) {
                panel.hide();
            }
            if let Some(affinity) = self.affinity.get_mut(&space) {
                affinity.mark_ordered_out();
            }
        }
    }

    /// A stale or uninstallable input shape could eat clicks. Drop every
    /// handle and make every panel mouse-transparent; bands keep drawing.
    pub(super) fn fail_handles(&mut self, error: String) {
        self.last_error = Some(error.clone());
        if self.shape_failure.is_none() {
            self.shape_failure = Some(error.clone());
            if let Some(diagnostics) = &self.diagnostics {
                let mut fields = BTreeMap::new();
                fields.insert("reason".into(), error);
                diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "underlay handle input shape failed",
                    fields,
                    BTreeMap::new(),
                ));
            }
        }
        for panel in self.panels.values_mut() {
            panel.disable_handles();
        }
    }

    /// Order the panel in only while its own Space is visible, and verify the
    /// binding once the WindowServer has had time to commit it. A panel
    /// reported on another Space is retired instead of reused (ADR-0024).
    fn apply_affinity(&mut self, space: SpaceId, visible: Option<bool>, now: Instant) -> bool {
        let Some(panel) = self.panels.get(&space) else {
            return false;
        };
        let window_number = panel.window.windowNumber();
        let affinity = self.affinity.entry(space).or_default();
        if affinity.must_order_out(visible) {
            panel.hide();
            affinity.mark_ordered_out();
        }
        if affinity.may_order_in(visible, now) {
            panel.order_in();
            affinity.mark_ordered_in(now);
        }
        if !affinity.should_check(now) {
            return false;
        }
        let Some(spaces) = window_spaces(window_number) else {
            return false;
        };
        matches!(
            affinity.resolve(spaces.contains(&space), now),
            AffinityVerdict::Misbound | AffinityVerdict::Abandoned
        )
    }

    /// Nothing to draw: drop every layer, clear the shape, and hide the window
    /// while keeping it resident for a later pass.
    pub(super) fn clear_active_panel(&mut self, space: SpaceId) {
        if let Some(panel) = self.panels.get_mut(&space) {
            panel.clear();
            panel.hide();
        }
        self.affinity.entry(space).or_default().mark_ordered_out();
    }

    /// Never let another Space's panel draw on the visible Space. macOS owns
    /// hide/show across Spaces (ADR-0028), but a panel bound to the wrong
    /// Space is not hidden by that machinery.
    pub(super) fn hide_other_panels(
        &mut self,
        active: SpaceId,
        visible: &Option<BTreeSet<SpaceId>>,
    ) {
        for (space, panel) in self.panels.iter_mut() {
            if *space == active {
                continue;
            }
            let space_visible = visible.as_ref().map(|spaces| spaces.contains(space));
            match space_visible {
                Some(false) => {
                    panel.hide();
                    if let Some(affinity) = self.affinity.get_mut(space) {
                        affinity.mark_ordered_out();
                    }
                }
                _ => {
                    if let Some(affinity) = self.affinity.get_mut(space) {
                        affinity.observe(space_visible);
                        if affinity.must_order_out(space_visible) {
                            panel.hide();
                            affinity.mark_ordered_out();
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn record_handle_capability(enabled: bool, diagnostics: &dyn DiagnosticsReporting) {
    let mut fields = BTreeMap::new();
    if enabled {
        fields.insert("status".into(), "supported".into());
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "underlay handle input capability",
            fields,
            BTreeMap::new(),
        ));
    } else {
        fields.insert("status".into(), "unsupported".into());
        fields.insert("handles".into(), "disabled".into());
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Error,
            "underlay handles unavailable",
            fields,
            BTreeMap::new(),
        ));
    }
}
