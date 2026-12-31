use super::lifecycle::record_handle_capability;
use super::panel::UnderlayPanel;
use super::plan::UnderlayPlan;
use super::types::UnderlayPanelAttributes;
use crate::input_shape;
use crate::overlay::{SpaceAffinity, visible_spaces};
use crate::presentation_specs::BackdropPresentationSpec;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSWindowCollectionBehavior, NSWindowLevel};
use slat_platform_api::legacy::{
    BackdropPresenting, BackdropSurface, DiagnosticsReporting, Rect, SpaceId,
};
use std::collections::{BTreeMap, BTreeSet};

/// Main-thread-owned Underlay panels, one per Space.
pub struct SystemUnderlay {
    pub(super) marker: MainThreadMarker,
    pub(super) presentation: BackdropPresentationSpec,
    /// Whether the private input shape is available at all. The Underlay needs
    /// it for nothing (ADR-0045), so it is recorded here only so the
    /// capability diagnostics stay attached to the same composition root.
    pub(super) handles_enabled: bool,
    /// Desired bands per Space, kept even while the panel is hidden or absent
    /// so a rebuild can repopulate it without waiting for another pass.
    pub(super) plans: BTreeMap<SpaceId, UnderlayPlan>,
    pub(super) panels: BTreeMap<SpaceId, UnderlayPanel>,
    /// Binding state per panel, kept across a rebuild so a panel that keeps
    /// landing on the wrong Space cannot recreate itself forever.
    pub(super) affinity: BTreeMap<SpaceId, SpaceAffinity>,
    pub(super) active_space: Option<SpaceId>,
    /// The last AppKit failure that did not disable handles.
    pub(super) last_error: Option<String>,
}

impl SystemUnderlay {
    /// A panel painter that probes the private input shape itself. Handles are
    /// drawn only when the capability is supported.
    pub fn new(presentation: BackdropPresentationSpec) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "underlay panels must be created on the AppKit main thread".to_string()
        })?;
        let handles_enabled = input_shape::ensure_supported(marker).is_ok();
        Self::new_with_handles(presentation, handles_enabled, None)
    }

    /// The composition root's entry: reads the one-time input-shape capability
    /// conclusion, records it on `diagnostics`, and enables handles only when
    /// the capability is supported.
    pub fn new_with_diagnostics(
        presentation: BackdropPresentationSpec,
        diagnostics: Box<dyn DiagnosticsReporting>,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "underlay panels must be created on the AppKit main thread".to_string()
        })?;
        let handles_enabled =
            input_shape::ensure_supported_with_diagnostics(marker, diagnostics.as_ref()).is_ok();
        Self::new_with_handles(presentation, handles_enabled, Some(diagnostics))
    }

    /// The explicit form, used by the probes to exercise both capability
    /// outcomes deterministically.
    ///
    /// `handles_enabled` is the input-shape conclusion. When it is false the
    /// panel still paints bands but draws no handle and installs no shape
    /// (fail closed: no invisible hit area, no second presenter).
    pub fn new_with_handles(
        presentation: BackdropPresentationSpec,
        handles_enabled: bool,
        diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "underlay panels must be created on the AppKit main thread".to_string()
        })?;
        if let Some(diagnostics) = diagnostics.as_deref() {
            record_handle_capability(handles_enabled, diagnostics);
        }
        Ok(Self {
            marker,
            presentation,
            handles_enabled,
            plans: BTreeMap::new(),
            panels: BTreeMap::new(),
            affinity: BTreeMap::new(),
            active_space: None,
            last_error: None,
        })
    }

    /// Whether the private input shape is available. Bands do not depend on
    /// it: after ADR-0045 the Underlay installs no shape at all.
    pub fn handles_enabled(&self) -> bool {
        self.handles_enabled
    }

    fn active_panel(&self) -> Option<&UnderlayPanel> {
        self.panels.get(&self.active_space?)
    }

    /// The last panel-level AppKit failure, if any.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// One entry per resident Space panel, including hidden panels with no
    /// layers. This is the diagnostic replacement for the old per-surface
    /// window attributes.
    pub fn panel_attributes(&self) -> Vec<UnderlayPanelAttributes> {
        self.panels
            .iter()
            .map(|(space, panel)| panel.attributes(*space))
            .collect()
    }

    /// Resident panels. A Space switch never changes this count; only a
    /// shrinking Known Space set does.
    pub fn panel_count(&self) -> usize {
        self.panels.len()
    }

    /// Backdrop band layers in the active Space's panel.
    pub fn layer_count(&self) -> usize {
        self.active_panel().map_or(0, |panel| panel.layers.len())
    }

    /// Handle layers in the active panel. Always zero: both handle kinds live
    /// on the Floating Overlay (ADR-0045).
    pub fn handle_layer_count(&self) -> usize {
        0
    }

    /// The installed input shape in the active panel. Always empty: the
    /// Underlay is permanently click-through (ADR-0045).
    pub fn input_shape_rects(&self) -> Vec<Rect> {
        Vec::new()
    }

    pub fn window_number(&self) -> isize {
        self.active_panel()
            .map(|panel| panel.window.windowNumber())
            .unwrap_or_default()
    }

    pub fn frame(&self) -> Rect {
        self.active_panel()
            .map_or_else(|| Rect::new(0.0, 0.0, 0.0, 0.0), |panel| panel.frame)
    }

    pub fn level(&self) -> NSWindowLevel {
        self.active_panel().map_or_else(
            || {
                crate::presentation::window_level(
                    crate::presentation_specs::BACKDROP_BAND_WINDOW_LEVEL,
                )
            },
            |panel| panel.window.level(),
        )
    }

    pub fn is_visible(&self) -> bool {
        self.active_panel()
            .is_some_and(|panel| panel.window.isVisible())
    }

    pub fn collection_behavior(&self) -> NSWindowCollectionBehavior {
        self.active_panel().map_or_else(
            || crate::presentation::behavior(self.presentation.collection_behavior),
            |panel| panel.window.collectionBehavior(),
        )
    }

    /// Retire panels whose Space is no longer Known. An empty set retires all.
    /// Identical to `BackdropPresenting::retain_spaces`; both entry points name
    /// the same Known Space set.
    pub fn retain_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.retain_spaces(spaces);
    }

    /// Advance implementation-owned time state (panel transitions, affinity
    /// retries) with the single tick's clock.
    pub(crate) fn advance(&mut self, now: std::time::Instant) {
        for panel in self.panels.values_mut() {
            panel.advance(now);
        }
        let due: Vec<SpaceId> = self
            .affinity
            .iter()
            .filter(|(_, affinity)| {
                affinity
                    .next_deadline()
                    .is_some_and(|deadline| now >= deadline)
            })
            .map(|(space, _)| *space)
            .collect();
        if due.is_empty() {
            return;
        }
        let visible = visible_spaces();
        for space in due {
            let Some(panel) = self.panels.get(&space) else {
                if self
                    .affinity
                    .get(&space)
                    .is_some_and(|a| a.abandon_retry_due(now))
                    && self.plans.contains_key(&space)
                {
                    self.refresh(space, visible.clone(), false);
                }
                continue;
            };
            let window_number = panel.window.windowNumber();
            let misbound = self.affinity.get_mut(&space).is_some_and(|affinity| {
                if !affinity.should_check(now) {
                    return false;
                }
                let Some(spaces) = crate::overlay::window_spaces(window_number) else {
                    return false;
                };
                matches!(
                    affinity.resolve(spaces.contains(&space), now),
                    crate::overlay::AffinityVerdict::Misbound
                        | crate::overlay::AffinityVerdict::Abandoned
                )
            });
            if misbound {
                if let Some(panel) = self.panels.remove(&space) {
                    panel.hide();
                }
                if let Some(affinity) = self.affinity.get_mut(&space) {
                    affinity.mark_ordered_out();
                }
            }
        }
    }

    /// Earliest instant the underlay needs the next tick.
    pub(crate) fn next_deadline(&self, frame: std::time::Duration) -> Option<std::time::Instant> {
        let panel = self
            .panels
            .values()
            .filter_map(|panel| panel.next_deadline(frame))
            .min();
        let affinity = self
            .affinity
            .values()
            .filter_map(crate::overlay::SpaceAffinity::next_deadline)
            .min();
        match (panel, affinity) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (left, right) => left.or(right),
        }
    }
}

impl BackdropPresenting for SystemUnderlay {
    fn present(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        let Some(space) = space else {
            // Global off-switch: pause, Stage Manager, or shutdown. Panels stay
            // allocated so a later Space reuses them.
            for panel in self.panels.values_mut() {
                panel.hide();
            }
            for affinity in self.affinity.values_mut() {
                affinity.mark_ordered_out();
            }
            self.active_space = None;
            return;
        };
        self.active_space = Some(space);
        let plan_changed = self.store_bands(space, surfaces);
        let visible = visible_spaces();
        self.refresh(space, visible.clone(), plan_changed);
        self.hide_other_panels(space, &visible);
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.plans.retain(|space, _| spaces.contains(space));
        self.panels.retain(|space, panel| {
            if spaces.contains(space) {
                return true;
            }
            panel.hide();
            false
        });
        self.affinity.retain(|space, _| spaces.contains(space));
    }
}
