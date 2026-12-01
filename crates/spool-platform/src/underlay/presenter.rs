use super::lifecycle::record_handle_capability;
use super::panel::UnderlayPanel;
use super::plan::{HandlePlan, UnderlayPlan};
use super::types::UnderlayPanelAttributes;
use crate::input_shape;
use crate::overlay::{SpaceAffinity, visible_spaces};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSWindowCollectionBehavior, NSWindowLevel};
use spool_domain::{
    BackdropPresentationSpec, BackdropPresenting, BackdropSurface, DiagnosticsReporting,
    InteractionPresentationSpec, Rect, SpaceId, SplitHandlePlacement,
};
use std::collections::{BTreeMap, BTreeSet};

/// Main-thread-owned Underlay panels, one per Space.
pub struct SystemUnderlay {
    pub(super) marker: MainThreadMarker,
    pub(super) presentation: BackdropPresentationSpec,
    pub(super) interaction_presentation: InteractionPresentationSpec,
    /// Whether this presenter was told to draw and install handles. Runtime
    /// shape failures turn it off for the rest of the process.
    pub(super) handles_enabled: bool,
    pub(super) shape_failure: Option<String>,
    pub(super) diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    /// Desired bands per Space, kept even while the panel is hidden or absent
    /// so a rebuild can repopulate it without waiting for another pass.
    pub(super) plans: BTreeMap<SpaceId, UnderlayPlan>,
    /// Desired handles per Space, with the same lifetime.
    pub(super) handles: BTreeMap<SpaceId, HandlePlan>,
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
        Self::new_with_handles(
            presentation,
            InteractionPresentationSpec::default(),
            handles_enabled,
            None,
        )
    }

    /// The composition root's entry: reads the one-time input-shape capability
    /// conclusion, records it on `diagnostics`, and enables handles only when
    /// the capability is supported.
    pub fn new_with_diagnostics(
        presentation: BackdropPresentationSpec,
        interaction_presentation: InteractionPresentationSpec,
        diagnostics: Box<dyn DiagnosticsReporting>,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "underlay panels must be created on the AppKit main thread".to_string()
        })?;
        let handles_enabled =
            input_shape::ensure_supported_with_diagnostics(marker, diagnostics.as_ref()).is_ok();
        Self::new_with_handles(
            presentation,
            interaction_presentation,
            handles_enabled,
            Some(diagnostics),
        )
    }

    /// The explicit form, used by the probes to exercise both capability
    /// outcomes deterministically.
    ///
    /// `handles_enabled` is the input-shape conclusion. When it is false the
    /// panel still paints bands but draws no handle and installs no shape
    /// (fail closed: no invisible hit area, no second presenter).
    pub fn new_with_handles(
        presentation: BackdropPresentationSpec,
        interaction_presentation: InteractionPresentationSpec,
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
            interaction_presentation,
            handles_enabled,
            shape_failure: None,
            diagnostics,
            plans: BTreeMap::new(),
            handles: BTreeMap::new(),
            panels: BTreeMap::new(),
            affinity: BTreeMap::new(),
            active_space: None,
            last_error: None,
        })
    }

    /// Whether handle layers are drawn and the input shape is installed.
    pub fn handles_enabled(&self) -> bool {
        self.effective_handles()
    }

    pub(super) fn effective_handles(&self) -> bool {
        self.handles_enabled && self.shape_failure.is_none()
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
            .map(|(space, panel)| panel.attributes(*space, self.effective_handles()))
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

    /// Handle layers (Slot Drag Handle plus Split Handles) in the active panel.
    pub fn handle_layer_count(&self) -> usize {
        self.active_panel()
            .map_or(0, UnderlayPanel::handle_layer_count)
    }

    /// The installed input shape in the active panel.
    pub fn input_shape_rects(&self) -> Vec<Rect> {
        if !self.effective_handles() {
            return Vec::new();
        }
        self.active_panel()
            .map(|panel| panel.shape.applied())
            .unwrap_or_default()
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
            || crate::presentation::window_level(self.presentation.focus.window_level),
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

    /// The focus band's corner radius, taken from its layer rather than the
    /// window (the panel itself is square).
    pub fn corner_radius(&self) -> f64 {
        self.active_panel().map_or(0.0, |panel| {
            panel.focus_layer().map_or(0.0, |layer| layer.corner_radius)
        })
    }

    /// The focus band's border width, taken from its layer.
    pub fn border_width(&self) -> f64 {
        self.active_panel().map_or(0.0, |panel| {
            panel.focus_layer().map_or(0.0, |layer| layer.border_width)
        })
    }

    /// The focus band's geometry, for the system probe's ADR-0029 check.
    pub fn focus_rect(&self) -> Option<Rect> {
        self.active_panel()
            .and_then(UnderlayPanel::focus_layer)
            .map(|layer| layer.surface.rect)
    }

    // ---- Handle input (the `InteractionPresenting` half of the panel). ----

    /// Replace one Space's Split Handles.
    pub fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        self.active_space = Some(space);
        let mut handles = self.handles.remove(&space).unwrap_or_default();
        handles.replace_splits(placements);
        if !handles.is_empty() {
            self.handles.insert(space, handles);
        }
        self.refresh(space, visible_spaces());
    }

    /// Pause, tiling-off or Stage Manager: drop every handle layer and clear
    /// the input shape, but keep every panel and band resident.
    pub fn clear_interaction_presentation(&mut self) {
        self.handles.clear();
        let spaces: Vec<SpaceId> = self
            .panels
            .keys()
            .chain(self.plans.keys())
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let visible = visible_spaces();
        for space in spaces {
            self.refresh(space, visible.clone());
        }
    }

    /// Retire panels whose Space is no longer Known. An empty set retires all.
    /// Identical to `BackdropPresenting::retain_spaces`; both entry points name
    /// the same Known Space set.
    pub fn retain_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.retain_spaces(spaces);
    }

    /// Forget a frozen gesture. The daemon calls this when it cancels pointer
    /// interactions (Space switch, pause, lost display). `false` means a freeze
    /// was released and the shape had to be reinstalled.
    pub fn release_drag_freeze(&mut self) {
        let mut failure = None;
        for panel in self.panels.values() {
            if let Err(error) = panel.shape.release_freeze() {
                failure = Some(error);
                break;
            }
        }
        if let Some(error) = failure {
            self.fail_handles(error);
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
        self.store_bands(space, surfaces);
        let visible = visible_spaces();
        self.refresh(space, visible.clone());
        self.hide_other_panels(space, &visible);
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.plans.retain(|space, _| spaces.contains(space));
        self.handles.retain(|space, _| spaces.contains(space));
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
