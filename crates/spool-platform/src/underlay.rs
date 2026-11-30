//! AppKit Underlay adapter. All Apple objects stay inside this module.
//!
//! One transparent `BelowNormal(1)` panel per Space. Every resident member is
//! a layer inside that panel: backdrop bands, the Slot Drag Handle and every
//! Split Handle. No member owns a child `NSWindow` (ADR-0038). Panels are
//! reused across layout passes and Space switches; only a shrinking Known
//! Space set retires them (ADR-0028).
//!
//! Input: the panel is a borderless non-activating panel, and the private input
//! shape is the static union of the current Space's handle rectangles. A click
//! on a visible handle therefore reaches Spool; every other pixel — including
//! every handle pixel a normal or floating window covers, because the panel
//! sits below them — reaches the application underneath. Bands and outlines
//! never enter the shape. The shape freezes between mouse down and mouse up, so
//! a drag that leaves the handle keeps working.
//!
//! Material: a panel cannot host one `NSVisualEffectView` per layer, but the
//! only band state that paints a material is `Focus`, and a Space has at most
//! one focus surface. The panel therefore keeps at most one effect view as a
//! movable subview and moves it with the focus band; every other band is a
//! plain `CALayer`. The blur, border and corner radius are the same AppKit
//! objects the per-window adapter used, so the merged form does not change the
//! focus band's appearance.
//!
//! A panel's Space is fixed by whichever Space is frontmost when it first
//! orders in, and re-ordering never rebinds it (ADR-0024). Every order-in here
//! therefore goes through [`SpaceAffinity`]: only while the panel's own Space
//! is visible, with a deferred read that destroys a panel found on another
//! Space instead of reusing it.

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSPanel, NSVisualEffectView, NSWindowCollectionBehavior,
    NSWindowLevel, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{
    BackdropPresentationSpec, BackdropPresenting, BackdropState, BackdropStyle, BackdropSurface,
    BackdropSurfaceKey, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
    InteractionPresentationSpec, NodeId, PresentationColor, Rect, SlotDragHandlePlacement, SpaceId,
    SplitHandlePlacement, SplitOrientation, WindowId,
};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Instant;

use super::interaction_input::{InteractionContentView, ShapeState};
use super::overlay::{AffinityVerdict, SpaceAffinity, place_layer, visible_spaces, window_spaces};

/// What one Space's underlay should draw as bands: one entry per stable
/// surface key.
///
/// This half never touches AppKit, so the key rules (dedupe, stable reuse,
/// empty set) are testable without a main thread.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct UnderlayPlan {
    layers: BTreeMap<BackdropSurfaceKey, UnderlayLayer>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UnderlayLayer {
    pub(crate) surface: BackdropSurface,
    pub(crate) style: BackdropStyle,
}

/// One Split Handle, keyed by the boundary it sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SplitHandleKey {
    split_id: NodeId,
    left_child_index: usize,
}

/// The handle members of one Space's underlay: the Slot Drag Handle and every
/// Split Handle, each with the engine-space rectangle the panel draws and the
/// input shape installs.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HandlePlan {
    slot: Option<SlotDragHandlePlacement>,
    splits: BTreeMap<SplitHandleKey, SplitHandlePlacement>,
}

impl HandlePlan {
    pub(crate) fn set_slot(&mut self, placement: Option<SlotDragHandlePlacement>) -> bool {
        if self.slot == placement {
            return false;
        }
        self.slot = placement;
        true
    }

    /// Replace the Split Handle set. Returns whether the set changed; unchanged
    /// means every key reuses its existing layer.
    pub(crate) fn replace_splits(&mut self, placements: &[SplitHandlePlacement]) -> bool {
        let next: BTreeMap<SplitHandleKey, SplitHandlePlacement> = placements
            .iter()
            .map(|placement| {
                (
                    SplitHandleKey {
                        split_id: placement.split_id,
                        left_child_index: placement.left_child_index,
                    },
                    placement.clone(),
                )
            })
            .collect();
        if next == self.splits {
            return false;
        }
        self.splits = next;
        true
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.slot.is_none() && self.splits.is_empty()
    }

    pub(crate) fn slot(&self) -> Option<&SlotDragHandlePlacement> {
        self.slot.as_ref()
    }

    pub(crate) fn splits(&self) -> impl Iterator<Item = &SplitHandlePlacement> {
        self.splits.values()
    }

    pub(crate) fn handle_count(&self) -> usize {
        usize::from(self.slot.is_some()) + self.splits.len()
    }

    /// The engine-space rectangles the input shape installs: interactive
    /// handles only. Bands, drag outlines and the maximized border are never
    /// part of it.
    pub(crate) fn input_rects(&self) -> Vec<Rect> {
        let mut rects = Vec::with_capacity(self.handle_count());
        if let Some(slot) = &self.slot {
            rects.push(slot.handle_rect);
        }
        for split in self.splits.values() {
            rects.push(split.handle_rect);
        }
        rects
    }
}

impl UnderlayPlan {
    /// Replace the plan with `surfaces`. A surface whose state has no band
    /// paint (a Floating state or a border-only drag state) does not produce a
    /// layer. Returns whether the layer set actually changed; unchanged means
    /// every key reuses its existing layer.
    pub(crate) fn replace(
        &mut self,
        presentation: &BackdropPresentationSpec,
        surfaces: &[BackdropSurface],
    ) -> bool {
        let mut next = BTreeMap::new();
        for surface in surfaces {
            let Some(style) = presentation.band_style(surface.state) else {
                continue;
            };
            // A stable key owns exactly one layer; the last surface for a key
            // wins, so a duplicated key never creates a second layer.
            next.insert(
                surface.key,
                UnderlayLayer {
                    surface: *surface,
                    style,
                },
            );
        }
        if next == self.layers {
            return false;
        }
        self.layers = next;
        true
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.layers.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&BackdropSurfaceKey, &UnderlayLayer)> {
        self.layers.iter()
    }

    #[cfg(test)]
    pub(crate) fn focus(&self) -> Option<&UnderlayLayer> {
        self.layers
            .values()
            .find(|layer| layer.surface.state == BackdropState::Focus)
    }

    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<BackdropSurfaceKey> {
        self.layers.keys().copied().collect()
    }
}

/// The engine-space frame a panel needs: the union of every band and handle
/// rectangle.
///
/// A union needs no display inventory, so a panel can be built on any display
/// and multi-display origins need no extra lookup. The panel is transparent and
/// its input shape is handles-only, so covering the gaps between disjoint
/// members is inert. The frame must cover the handles as well as the bands;
/// otherwise a handle outside every band would be clipped.
pub(crate) fn panel_frame(plan: &UnderlayPlan, handles: &HandlePlan) -> Option<Rect> {
    let band_rects = plan.iter().map(|(_, layer)| layer.surface.rect);
    union_of(band_rects)
        .map(|bands| match union_of(handles.input_rects().into_iter()) {
            Some(handles) => union(bands, handles),
            None => bands,
        })
        .or_else(|| union_of(handles.input_rects().into_iter()))
}

fn union_of(rects: impl Iterator<Item = Rect>) -> Option<Rect> {
    let mut rects = rects;
    let first = rects.next()?;
    Some(rects.fold(first, union))
}

fn union(left: Rect, right: Rect) -> Rect {
    let x = left.origin.x.min(right.origin.x);
    let y = left.origin.y.min(right.origin.y);
    let max_x = (left.origin.x + left.size.width).max(right.origin.x + right.size.width);
    let max_y = (left.origin.y + left.size.height).max(right.origin.y + right.size.height);
    Rect::new(x, y, max_x - x, max_y - y)
}

/// Handle layers sit above every band layer. Band layers use their index as
/// `zPosition`, so adding the configured handle offset to the band count keeps
/// the relative order regardless of how many bands the Space paints.
pub(crate) fn handle_z(band_count: usize, handle_layer_z: f64) -> f64 {
    band_count as f64 + handle_layer_z
}

/// Translate an engine-space rectangle into the panel's flipped layer
/// coordinate space. Engine rectangles are global with a top-left origin;
/// layers use the panel's bottom-left origin.
pub(crate) fn panel_layer_rect(rect: Rect, panel: Rect) -> Rect {
    let local_x = rect.origin.x - panel.origin.x;
    let local_top = rect.origin.y - panel.origin.y;
    Rect::new(
        local_x,
        panel.size.height - local_top - rect.size.height,
        rect.size.width,
        rect.size.height,
    )
}

/// One drawn band layer and the facts a probe may assert about it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnderlayLayerFacts {
    pub key: BackdropSurfaceKey,
    pub state: BackdropState,
    /// Engine-space rectangle this layer covers.
    pub rect: Rect,
    pub hidden: bool,
    pub z_position: f64,
}

/// Panel-level facts for diagnostics and the system probe.
#[derive(Debug, Clone, PartialEq)]
pub struct UnderlayPanelAttributes {
    pub space: SpaceId,
    pub window_number: isize,
    pub frame: Rect,
    pub level: isize,
    pub is_visible: bool,
    pub ignores_mouse_events: bool,
    pub nonactivating_panel: bool,
    pub accepts_first_mouse: bool,
    pub becomes_key_only_if_needed: bool,
    pub transient: bool,
    pub ignores_cycle: bool,
    pub can_join_all_spaces: bool,
    /// Backdrop band layers (not handles).
    pub layer_count: usize,
    pub layer_keys: Vec<BackdropSurfaceKey>,
    /// Each band layer with its state and rectangle. This is the set the
    /// resident-member invariant is stated over: it must equal the Space's
    /// current band set, which is empty, the focus band, or the maximized ring.
    pub layers: Vec<UnderlayLayerFacts>,
    /// Band layers whose `hidden` is false.
    pub visible_layer_count: usize,
    /// Drawn Slot Drag Handle plus Split Handle layers.
    pub handle_layer_count: usize,
    /// The installed window-local input shape in top-left points. Empty means
    /// every click passes through.
    pub input_shape_rects: Vec<Rect>,
    pub windowserver_is_onscreen: Option<bool>,
}

/// Why applying a desired state to a panel failed. A shape failure is the
/// dangerous direction (a stale or uninstallable region could eat clicks), so
/// it disables handles instead of only recording an error.
#[derive(Debug)]
enum UnderlayError {
    Shape(String),
    Layer(String),
}

/// Main-thread-owned Underlay panels, one per Space.
pub struct SystemUnderlay {
    marker: MainThreadMarker,
    presentation: BackdropPresentationSpec,
    interaction_presentation: InteractionPresentationSpec,
    /// Whether this presenter was told to draw and install handles. Runtime
    /// shape failures turn it off for the rest of the process.
    handles_enabled: bool,
    shape_failure: Option<String>,
    diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    /// Desired bands per Space, kept even while the panel is hidden or absent
    /// so a rebuild can repopulate it without waiting for another pass.
    plans: BTreeMap<SpaceId, UnderlayPlan>,
    /// Desired handles per Space, with the same lifetime.
    handles: BTreeMap<SpaceId, HandlePlan>,
    panels: BTreeMap<SpaceId, UnderlayPanel>,
    /// Binding state per panel, kept across a rebuild so a panel that keeps
    /// landing on the wrong Space cannot recreate itself forever.
    affinity: BTreeMap<SpaceId, SpaceAffinity>,
    active_space: Option<SpaceId>,
    /// The last AppKit failure that did not disable handles.
    last_error: Option<String>,
}

struct UnderlayPanel {
    window: objc2::rc::Retained<NSPanel>,
    content: objc2::rc::Retained<InteractionContentView>,
    root: objc2::rc::Retained<CALayer>,
    /// Engine-space union of every drawn member (bands and handles).
    frame: Rect,
    shape: Rc<ShapeState>,
    handles_enabled: bool,
    layers: BTreeMap<BackdropSurfaceKey, PanelLayer>,
    /// The pill layer is created once and only hidden between presentations.
    slot_layer: Option<objc2::rc::Retained<CALayer>>,
    slot: Option<SlotDragHandlePlacement>,
    slot_drawn: bool,
    splits: BTreeMap<SplitHandleKey, SplitHandlePlacement>,
    split_layers: BTreeMap<SplitHandleKey, objc2::rc::Retained<CALayer>>,
}

/// One drawn band. `effect_view` is set exactly for a material band; its layer
/// is then the effect view's layer instead of a plain root sublayer.
struct PanelLayer {
    surface: BackdropSurface,
    style: BackdropStyle,
    layer: objc2::rc::Retained<CALayer>,
    effect_view: Option<objc2::rc::Retained<NSVisualEffectView>>,
    tint: Option<objc2::rc::Retained<CALayer>>,
    corner_radius: f64,
    border_width: f64,
}

impl SystemUnderlay {
    /// A panel painter that probes the private input shape itself. Handles are
    /// drawn only when the capability is supported.
    pub fn new(presentation: BackdropPresentationSpec) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "underlay panels must be created on the AppKit main thread".to_string()
        })?;
        let handles_enabled = super::input_shape::ensure_supported(marker).is_ok();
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
            super::input_shape::ensure_supported_with_diagnostics(marker, diagnostics.as_ref())
                .is_ok();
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

    fn effective_handles(&self) -> bool {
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
            || super::presentation::window_level(self.presentation.focus.window_level),
            |panel| panel.window.level(),
        )
    }

    pub fn is_visible(&self) -> bool {
        self.active_panel()
            .is_some_and(|panel| panel.window.isVisible())
    }

    pub fn collection_behavior(&self) -> NSWindowCollectionBehavior {
        self.active_panel().map_or_else(
            || super::presentation::behavior(self.presentation.collection_behavior),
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

    /// Present the Slot Drag Handle for one Space. `None` hides it; the panel
    /// stays resident.
    pub fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        self.active_space = Some(space);
        let mut handles = self.handles.remove(&space).unwrap_or_default();
        handles.set_slot(placement);
        if !handles.is_empty() {
            self.handles.insert(space, handles);
        }
        self.refresh(space, visible_spaces());
    }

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

    /// Legacy Space-less entry: `Some` can name its Space, `None` hides every
    /// resident Slot Drag Handle. Other Spaces keep their split handles.
    pub fn update_slot_drag_handle(&mut self, placement: Option<SlotDragHandlePlacement>) {
        match placement {
            Some(placement) => {
                self.update_slot_drag_handle_for_space(placement.space_id, Some(placement));
            }
            None => {
                for space in self.handles.keys().copied().collect::<Vec<_>>() {
                    self.update_slot_drag_handle_for_space(space, None);
                }
            }
        }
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

    fn store_bands(&mut self, space: SpaceId, surfaces: &[BackdropSurface]) {
        let mut plan = UnderlayPlan::default();
        plan.replace(&self.presentation, surfaces);
        if plan.is_empty() {
            self.plans.remove(&space);
        } else {
            self.plans.insert(space, plan);
        }
    }

    /// Rebuild one Space's panel from the desired state.
    fn refresh(&mut self, space: SpaceId, visible: Option<BTreeSet<SpaceId>>) {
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
            let level = super::presentation::window_level(self.presentation.focus.window_level);
            let behavior = super::presentation::behavior(self.presentation.collection_behavior);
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
    fn fail_handles(&mut self, error: String) {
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
    fn clear_active_panel(&mut self, space: SpaceId) {
        if let Some(panel) = self.panels.get_mut(&space) {
            panel.clear();
            panel.hide();
        }
        self.affinity.entry(space).or_default().mark_ordered_out();
    }

    /// Never let another Space's panel draw on the visible Space. macOS owns
    /// hide/show across Spaces (ADR-0028), but a panel bound to the wrong
    /// Space is not hidden by that machinery.
    fn hide_other_panels(&mut self, active: SpaceId, visible: &Option<BTreeSet<SpaceId>>) {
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

impl UnderlayPanel {
    fn new(
        marker: MainThreadMarker,
        frame: Rect,
        level: NSWindowLevel,
        behavior: NSWindowCollectionBehavior,
        handles_enabled: bool,
    ) -> Result<Self, String> {
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(marker),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setOpaque(false);
        window.setHasShadow(false);
        // Stay mouse-transparent until `apply` has installed a matching shape.
        // A window that accepts clicks before its shape is in place would eat
        // every click over the panel frame.
        window.setIgnoresMouseEvents(true);
        window.setBecomesKeyOnlyIfNeeded(true);
        window.setWorksWhenModal(true);
        window.setAcceptsMouseMovedEvents(true);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setLevel(level);
        window.setCollectionBehavior(behavior);
        let shape = Rc::new(ShapeState::new(frame));
        shape.set_window_number(window.windowNumber());
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(frame.size.width, frame.size.height),
        );
        let content = InteractionContentView::with_frame(bounds, Rc::clone(&shape));
        content.setWantsLayer(true);
        let root = content
            .layer()
            .ok_or_else(|| "the underlay panel did not create a layer".to_string())?;
        place_layer(&root, bounds);
        window.setContentView(Some(&content));
        window.setFrame_display(super::appkit::engine_rect_to_appkit(frame), false);
        Ok(Self {
            window,
            content,
            root,
            frame,
            shape,
            handles_enabled,
            layers: BTreeMap::new(),
            slot_layer: None,
            slot: None,
            slot_drawn: false,
            splits: BTreeMap::new(),
            split_layers: BTreeMap::new(),
        })
    }

    fn attributes(&self, space: SpaceId, handles_enabled: bool) -> UnderlayPanelAttributes {
        let behavior = self.window.collectionBehavior();
        let window_number = self.window.windowNumber();
        let layers: Vec<UnderlayLayerFacts> = self
            .layers
            .iter()
            .map(|(key, layer)| UnderlayLayerFacts {
                key: *key,
                state: layer.surface.state,
                rect: layer.surface.rect,
                hidden: layer.layer.isHidden(),
                z_position: layer.layer.zPosition(),
            })
            .collect();
        UnderlayPanelAttributes {
            space,
            window_number,
            frame: self.frame,
            level: self.window.level(),
            is_visible: self.window.isVisible(),
            ignores_mouse_events: self.window.ignoresMouseEvents(),
            nonactivating_panel: self
                .window
                .styleMask()
                .contains(NSWindowStyleMask::NonactivatingPanel),
            accepts_first_mouse: self.content.acceptsFirstMouse(None),
            becomes_key_only_if_needed: self.window.becomesKeyOnlyIfNeeded(),
            transient: behavior.contains(NSWindowCollectionBehavior::Transient),
            ignores_cycle: behavior.contains(NSWindowCollectionBehavior::IgnoresCycle),
            can_join_all_spaces: behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
            layer_count: self.layers.len(),
            layer_keys: self.layers.keys().copied().collect(),
            visible_layer_count: layers.iter().filter(|layer| !layer.hidden).count(),
            layers,
            handle_layer_count: self.handle_layer_count(),
            input_shape_rects: if handles_enabled {
                self.shape.applied()
            } else {
                Vec::new()
            },
            windowserver_is_onscreen: (window_number > 0)
                .then(|| {
                    super::cg::window_by_id(WindowId(window_number as u32))
                        .ok()
                        .flatten()
                        .map(|window| window.is_on_screen)
                })
                .flatten(),
        }
    }

    fn handle_layer_count(&self) -> usize {
        usize::from(self.slot_drawn) + self.split_layers.len()
    }

    /// Apply the desired band and handle state: drop vanished keys, reuse the
    /// layer of every key that persists, create only genuinely new keys, then
    /// resize the panel and install the shape.
    fn apply(
        &mut self,
        plan: &UnderlayPlan,
        handles: &HandlePlan,
        presentation: InteractionPresentationSpec,
        handles_enabled: bool,
    ) -> Result<(), UnderlayError> {
        self.handles_enabled = handles_enabled;
        self.apply_bands(plan)?;
        self.apply_handles(handles, presentation)?;
        let Some(frame) = panel_frame(plan, handles) else {
            return Err(UnderlayError::Layer(
                "an underlay panel needs at least one member".into(),
            ));
        };
        if frame != self.frame {
            self.set_frame(frame);
        }
        for layer in self.layers.values_mut() {
            Self::place(layer, self.frame);
        }
        self.place_handles(presentation);
        if self.handles_enabled {
            self.shape
                .update(self.frame, handles.input_rects())
                .map_err(UnderlayError::Shape)?;
            // Only now may the panel accept clicks: the installed shape is
            // the sole thing keeping non-handle pixels click-through.
            self.window.setIgnoresMouseEvents(false);
        } else {
            self.window.setIgnoresMouseEvents(true);
        }
        Ok(())
    }

    fn apply_bands(&mut self, plan: &UnderlayPlan) -> Result<(), UnderlayError> {
        let mut next = BTreeMap::new();
        for (index, (key, entry)) in plan.iter().enumerate() {
            let mut layer = match self.layers.remove(key) {
                Some(existing)
                    if existing.style.material.is_some() == entry.style.material.is_some() =>
                {
                    existing
                }
                Some(existing) => {
                    self.remove_layer(existing);
                    Self::create_layer(&self.content, &self.root, entry)
                        .map_err(UnderlayError::Layer)?
                }
                None => Self::create_layer(&self.content, &self.root, entry)
                    .map_err(UnderlayError::Layer)?,
            };
            layer.surface = entry.surface;
            layer.style = entry.style;
            layer.layer.setZPosition(index as f64);
            if let (Some(view), Some(material)) = (&layer.effect_view, entry.style.material) {
                view.setMaterial(super::presentation::material(material));
                view.setBlendingMode(super::presentation::blending(entry.style.blending));
                view.setState(super::presentation::state(entry.style.effect_state));
            }
            Self::apply_style(&mut layer);
            next.insert(*key, layer);
        }
        for (_, leftover) in std::mem::take(&mut self.layers) {
            self.remove_layer(leftover);
        }
        self.layers = next;
        Ok(())
    }

    fn apply_handles(
        &mut self,
        handles: &HandlePlan,
        presentation: InteractionPresentationSpec,
    ) -> Result<(), UnderlayError> {
        let z = handle_z(self.layers.len(), presentation.handle_layer_z);
        // Slot Drag Handle: the layer is created once and hidden between
        // presentations.
        if self.handles_enabled {
            match handles.slot() {
                Some(placement) => {
                    let layer = match &self.slot_layer {
                        Some(layer) => objc2::rc::Retained::clone(layer),
                        None => {
                            let spec = presentation.slot_drag_handle;
                            let layer =
                                pill_layer(spec.fill_color, spec.fill_alpha, spec.corner_radius, z);
                            self.root.addSublayer(&layer);
                            self.slot_layer = Some(objc2::rc::Retained::clone(&layer));
                            layer
                        }
                    };
                    layer.setZPosition(z);
                    layer.setHidden(false);
                    self.slot = Some(placement.clone());
                    self.slot_drawn = true;
                }
                None => {
                    if let Some(layer) = &self.slot_layer {
                        layer.setHidden(true);
                    }
                    self.slot = None;
                    self.slot_drawn = false;
                }
            }
        } else {
            self.slot = None;
            self.slot_drawn = false;
        }

        // Split Handles: same reuse rules as bands, keyed by the boundary.
        let active: BTreeMap<SplitHandleKey, SplitHandlePlacement> = if self.handles_enabled {
            handles
                .splits()
                .map(|placement| {
                    (
                        SplitHandleKey {
                            split_id: placement.split_id,
                            left_child_index: placement.left_child_index,
                        },
                        placement.clone(),
                    )
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        let removed: Vec<_> = self
            .split_layers
            .keys()
            .filter(|key| !active.contains_key(key))
            .copied()
            .collect();
        for key in removed {
            if let Some(layer) = self.split_layers.remove(&key) {
                layer.removeFromSuperlayer();
            }
        }
        for key in active.keys() {
            if !self.split_layers.contains_key(key) {
                let layer = pill_layer(
                    PresentationColor::Label,
                    presentation.handle_thumb_alpha,
                    presentation.handle_corner_radius,
                    z,
                );
                self.root.addSublayer(&layer);
                self.split_layers.insert(*key, layer);
            }
        }
        for layer in self.split_layers.values() {
            layer.setZPosition(z);
            layer.setHidden(false);
        }
        self.splits = active;
        Ok(())
    }

    fn place_handles(&self, presentation: InteractionPresentationSpec) {
        if !self.handles_enabled {
            return;
        }
        if self.slot_drawn
            && let (Some(layer), Some(placement)) = (&self.slot_layer, &self.slot)
        {
            place_layer(layer, self.layer_frame(placement.handle_rect));
        }
        for (key, placement) in &self.splits {
            if let Some(layer) = self.split_layers.get(key) {
                place_layer(
                    layer,
                    self.layer_frame(split_handle_pill_rect(placement, presentation)),
                );
            }
        }
    }

    fn layer_frame(&self, engine_rect: Rect) -> NSRect {
        let rect = panel_layer_rect(engine_rect, self.frame);
        NSRect::new(
            NSPoint::new(rect.origin.x, rect.origin.y),
            NSSize::new(rect.size.width, rect.size.height),
        )
    }

    /// Drop every layer and clear the shape, keeping the window resident.
    pub(crate) fn clear(&mut self) {
        for (_, layer) in std::mem::take(&mut self.layers) {
            self.remove_layer(layer);
        }
        if let Some(layer) = self.slot_layer.take() {
            layer.removeFromSuperlayer();
        }
        self.slot = None;
        self.slot_drawn = false;
        for (_, layer) in std::mem::take(&mut self.split_layers) {
            layer.removeFromSuperlayer();
        }
        self.splits.clear();
        if self.handles_enabled {
            let _ = self.shape.set_handles(Vec::new());
        }
    }

    /// Input is unavailable: stop drawing handles and let every click through.
    fn disable_handles(&mut self) {
        self.handles_enabled = false;
        self.slot = None;
        self.slot_drawn = false;
        for (_, layer) in std::mem::take(&mut self.split_layers) {
            layer.removeFromSuperlayer();
        }
        self.splits.clear();
        self.window.setIgnoresMouseEvents(true);
    }

    fn focus_layer(&self) -> Option<&PanelLayer> {
        self.layers
            .values()
            .find(|layer| layer.surface.state == BackdropState::Focus)
    }

    fn create_layer(
        content: &InteractionContentView,
        root: &CALayer,
        entry: &UnderlayLayer,
    ) -> Result<PanelLayer, String> {
        let (layer, effect_view) = match entry.style.material {
            Some(material) => {
                let marker = MainThreadMarker::new()
                    .ok_or_else(|| "underlay layers live on the main thread".to_string())?;
                let view = NSVisualEffectView::initWithFrame(
                    NSVisualEffectView::alloc(marker),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
                );
                view.setMaterial(super::presentation::material(material));
                view.setBlendingMode(super::presentation::blending(entry.style.blending));
                view.setState(super::presentation::state(entry.style.effect_state));
                view.setWantsLayer(true);
                let layer = view
                    .layer()
                    .ok_or_else(|| "the focus band did not create a layer".to_string())?;
                content.addSubview(&view);
                (layer, Some(view))
            }
            None => {
                let layer = CALayer::new();
                root.addSublayer(&layer);
                (layer, None)
            }
        };
        Ok(PanelLayer {
            surface: entry.surface,
            style: entry.style,
            layer,
            effect_view,
            tint: None,
            corner_radius: 0.0,
            border_width: 0.0,
        })
    }

    fn remove_layer(&self, layer: PanelLayer) {
        match layer.effect_view {
            Some(view) => view.removeFromSuperview(),
            None => layer.layer.removeFromSuperlayer(),
        }
    }

    fn apply_style(layer: &mut PanelLayer) {
        let style = layer.style;
        let corner_radius = layer.surface.corner_radius;
        layer.layer.setCornerRadius(corner_radius);
        layer.layer.setMasksToBounds(true);
        match &style.border {
            Some(paint) => {
                layer.layer.setBorderWidth(style.border_width);
                layer
                    .layer
                    .setBorderColor(Some(&super::presentation::backdrop_color(*paint).CGColor()));
                layer.border_width = style.border_width;
            }
            None => {
                layer.layer.setBorderWidth(0.0);
                layer.layer.setBorderColor(None);
                layer.border_width = 0.0;
            }
        }
        match &style.background {
            Some(paint) => {
                let tint = layer.tint.get_or_insert_with(|| {
                    let tint = CALayer::new();
                    layer.layer.addSublayer(&tint);
                    tint
                });
                tint.setBackgroundColor(Some(
                    &super::presentation::backdrop_color(*paint).CGColor(),
                ));
            }
            None => {
                if let Some(tint) = layer.tint.take() {
                    tint.removeFromSuperlayer();
                }
            }
        }
        layer.corner_radius = corner_radius;
    }

    fn place(layer: &mut PanelLayer, panel: Rect) {
        let rect = panel_layer_rect(layer.surface.rect, panel);
        let frame = NSRect::new(
            NSPoint::new(rect.origin.x, rect.origin.y),
            NSSize::new(rect.size.width, rect.size.height),
        );
        match &layer.effect_view {
            Some(view) => view.setFrame(frame),
            None => place_layer(&layer.layer, frame),
        }
        if let Some(tint) = &layer.tint {
            tint.setFrame(NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(rect.size.width, rect.size.height),
            ));
        }
    }

    fn set_frame(&mut self, frame: Rect) {
        self.frame = frame;
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(frame.size.width, frame.size.height),
        );
        self.window
            .setFrame_display(super::appkit::engine_rect_to_appkit(frame), true);
        self.content.setFrame(bounds);
        place_layer(&self.root, bounds);
    }

    fn hide(&self) {
        self.window.orderOut(None);
    }

    /// The binding moment: only called while this panel's own Space is visible.
    fn order_in(&self) {
        self.window.orderFrontRegardless();
    }
}

impl Drop for UnderlayPanel {
    fn drop(&mut self) {
        self.window.orderOut(None);
    }
}

fn record_handle_capability(enabled: bool, diagnostics: &dyn DiagnosticsReporting) {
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

/// The thumb geometry the per-handle windows used before the overlay. The
/// vertical-boundary branch keeps its historical centering: it positions the
/// pill using the capped length, not the scaled one.
pub(crate) fn split_handle_pill_rect(
    placement: &SplitHandlePlacement,
    presentation: InteractionPresentationSpec,
) -> Rect {
    let handle = placement.handle_rect;
    let thickness = presentation.handle_thumb_thickness;
    match placement.orientation {
        SplitOrientation::Horizontal => {
            let length = handle.size.height.min(presentation.handle_thumb_max_length)
                * presentation.handle_thumb_fraction;
            Rect::new(
                handle.origin.x + (handle.size.width - thickness) / 2.0,
                handle.origin.y + (handle.size.height - length) / 2.0,
                thickness,
                length,
            )
        }
        SplitOrientation::Vertical => {
            let capped = handle.size.width.min(presentation.handle_thumb_max_length);
            Rect::new(
                handle.origin.x + (handle.size.width - capped) / 2.0,
                handle.origin.y + (handle.size.height - thickness) / 2.0,
                capped * presentation.handle_thumb_fraction,
                thickness,
            )
        }
    }
}

fn pill_layer(
    color: PresentationColor,
    alpha: f64,
    corner_radius: f64,
    z: f64,
) -> objc2::rc::Retained<CALayer> {
    let layer = CALayer::new();
    layer.setBackgroundColor(Some(
        &super::presentation::color(color)
            .colorWithAlphaComponent(alpha)
            .CGColor(),
    ));
    layer.setCornerRadius(corner_radius);
    layer.setMasksToBounds(true);
    layer.setZPosition(z);
    layer
}

#[cfg(test)]
mod tests {
    use super::{
        HandlePlan, UnderlayPlan, handle_z, panel_frame, panel_layer_rect, split_handle_pill_rect,
        union,
    };
    use spool_domain::{
        BackdropColor, BackdropPresentationSpec, BackdropState, BackdropSurface,
        BackdropSurfaceKey, InteractionPresentationSpec, NodeId, Rect, SlotDragHandlePlacement,
        SpaceId, SplitHandlePlacement, SplitOrientation, WindowId,
    };

    fn surface(key: BackdropSurfaceKey, state: BackdropState, rect: Rect) -> BackdropSurface {
        BackdropSurface {
            key,
            state,
            rect,
            corner_radius: 16.0,
        }
    }

    fn focus(window: u32, rect: Rect) -> BackdropSurface {
        surface(
            BackdropSurfaceKey::Window(WindowId(window)),
            BackdropState::Focus,
            rect,
        )
    }

    fn slot(rect: Rect) -> SlotDragHandlePlacement {
        SlotDragHandlePlacement {
            space_id: SpaceId(3),
            source_slot: 0,
            source_window: WindowId(1),
            slot_rect: Rect::new(rect.origin.x, rect.origin.y, 400.0, 300.0),
            handle_rect: rect,
            visible_rects: Vec::new(),
        }
    }

    fn placement(orientation: SplitOrientation, handle: Rect) -> SplitHandlePlacement {
        SplitHandlePlacement {
            split_id: NodeId(3),
            left_child_index: 0,
            orientation,
            handle_rect: handle,
            parent_rect: Rect::new(0.0, 0.0, 1000.0, 800.0),
            available_length: 1000.0,
        }
    }

    fn empty_handles() -> HandlePlan {
        HandlePlan::default()
    }

    // ---- Band planning (unchanged rules, now shared with handles). ----

    #[test]
    fn a_key_owns_exactly_one_layer_and_the_last_surface_wins() {
        let presentation = BackdropPresentationSpec::default();
        let key = BackdropSurfaceKey::Window(WindowId(1));
        let mut plan = UnderlayPlan::default();
        assert!(plan.replace(
            &presentation,
            &[
                surface(
                    key,
                    BackdropState::DragTarget,
                    Rect::new(0.0, 0.0, 10.0, 10.0)
                ),
                surface(key, BackdropState::Focus, Rect::new(0.0, 0.0, 20.0, 20.0)),
            ],
        ));
        assert_eq!(plan.len(), 1);
        assert_eq!(
            plan.focus().map(|layer| layer.surface.rect.size.width),
            Some(20.0)
        );
    }

    #[test]
    fn distinct_keys_become_distinct_layers() {
        let presentation = BackdropPresentationSpec::default();
        let mut plan = UnderlayPlan::default();
        plan.replace(
            &presentation,
            &[
                focus(1, Rect::new(0.0, 0.0, 100.0, 100.0)),
                surface(
                    BackdropSurfaceKey::SplitResize,
                    BackdropState::SplitResize,
                    Rect::new(100.0, 0.0, 50.0, 100.0),
                ),
            ],
        );
        assert_eq!(plan.len(), 2);
        assert_eq!(plan.keys().len(), 2);
    }

    #[test]
    fn a_surface_with_no_band_paint_produces_no_layer() {
        let presentation = BackdropPresentationSpec::default();
        let mut plan = UnderlayPlan::default();
        // The default drag band keeps no border and has no background; its
        // outline belongs to the Floating overlay.
        assert!(!plan.replace(
            &presentation,
            &[surface(
                BackdropSurfaceKey::Window(WindowId(4)),
                BackdropState::DragSource,
                Rect::new(0.0, 0.0, 100.0, 100.0),
            )],
        ));
        assert!(plan.is_empty());

        // A configured tint gives the drag band something to draw.
        let mut tinted = BackdropPresentationSpec::default();
        tinted.drag_source.background = BackdropColor::Rgba(255, 255, 255, 32);
        assert!(plan.replace(
            &tinted,
            &[surface(
                BackdropSurfaceKey::Window(WindowId(4)),
                BackdropState::DragSource,
                Rect::new(0.0, 0.0, 100.0, 100.0),
            )],
        ));
        assert_eq!(plan.len(), 1);
    }

    #[test]
    fn an_unchanged_plan_reports_reuse_and_an_empty_plan_clears_it() {
        let presentation = BackdropPresentationSpec::default();
        let surfaces = [focus(1, Rect::new(0.0, 0.0, 100.0, 100.0))];
        let mut plan = UnderlayPlan::default();
        assert!(plan.replace(&presentation, &surfaces));
        assert!(
            !plan.replace(&presentation, &surfaces),
            "an unchanged surface set must reuse every layer"
        );
        assert!(plan.replace(&presentation, &[]));
        assert!(plan.is_empty());
    }

    #[test]
    fn the_panel_frame_is_the_union_of_its_bands() {
        let presentation = BackdropPresentationSpec::default();
        let mut plan = UnderlayPlan::default();
        assert_eq!(panel_frame(&plan, &empty_handles()), None);
        plan.replace(
            &presentation,
            &[
                focus(1, Rect::new(20.0, 30.0, 100.0, 50.0)),
                surface(
                    BackdropSurfaceKey::SplitResize,
                    BackdropState::SplitResize,
                    Rect::new(0.0, 10.0, 40.0, 200.0),
                ),
            ],
        );
        assert_eq!(
            panel_frame(&plan, &empty_handles()),
            Some(Rect::new(0.0, 10.0, 120.0, 200.0))
        );
        assert_eq!(
            union(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Rect::new(0.0, 0.0, 10.0, 10.0)
            ),
            Rect::new(0.0, 0.0, 10.0, 10.0)
        );
    }

    #[test]
    fn a_band_keeps_its_geometry_inside_a_larger_panel() {
        // Engine coordinates are top-left; the layer's y is measured from the
        // panel's bottom edge.
        assert_eq!(
            panel_layer_rect(
                Rect::new(120.0, 130.0, 100.0, 50.0),
                Rect::new(100.0, 100.0, 400.0, 300.0),
            ),
            Rect::new(20.0, 300.0 - 30.0 - 50.0, 100.0, 50.0)
        );
    }

    #[test]
    fn an_idle_space_draws_no_layer_and_installs_no_shape() {
        // No surfaces, no handles: the panel frame is empty, so `refresh`
        // clears the resident panel instead of drawing. The same pure facts
        // that drive that path are asserted here.
        let presentation = BackdropPresentationSpec::default();
        let mut plan = UnderlayPlan::default();
        let handles = HandlePlan::default();
        assert!(!plan.replace(&presentation, &[]));
        assert!(plan.is_empty());
        assert_eq!(panel_frame(&plan, &handles), None);
        assert_eq!(handles.input_rects(), Vec::new());

        // The shape model agrees: no handles is an empty desired shape, which
        // the installer turns into "every click passes through".
        let shape = crate::input_shape::ShapeModel::new(Rect::new(0.0, 0.0, 100.0, 100.0));
        assert_eq!(shape.desired(), Vec::<Rect>::new());
    }

    #[test]
    fn the_band_layer_set_is_exactly_the_surface_set() {
        let presentation = BackdropPresentationSpec::default();
        let focus_key = BackdropSurfaceKey::Window(WindowId(1));
        let resize_key = BackdropSurfaceKey::SplitResize;
        let mut plan = UnderlayPlan::default();
        plan.replace(
            &presentation,
            &[
                focus(1, Rect::new(0.0, 0.0, 100.0, 100.0)),
                surface(
                    resize_key,
                    BackdropState::SplitResize,
                    Rect::new(100.0, 0.0, 50.0, 100.0),
                ),
            ],
        );
        let drawn: Vec<(BackdropSurfaceKey, BackdropState)> = plan
            .iter()
            .map(|(key, layer)| (*key, layer.surface.state))
            .collect();
        assert_eq!(
            drawn,
            vec![
                (focus_key, BackdropState::Focus),
                (resize_key, BackdropState::SplitResize),
            ],
            "one layer per resident member, with no extra or missing key"
        );
    }

    #[test]
    fn the_maximized_border_disappears_when_the_mode_ends() {
        let presentation = BackdropPresentationSpec::default();
        let window_key = BackdropSurfaceKey::Window(WindowId(7));
        let mut plan = UnderlayPlan::default();
        assert!(plan.replace(
            &presentation,
            &[surface(
                window_key,
                BackdropState::Maximized,
                Rect::new(0.0, 25.0, 1000.0, 750.0),
            )],
        ));
        assert!(
            plan.iter()
                .any(|(_, layer)| layer.surface.state == BackdropState::Maximized),
            "maximize draws its border layer"
        );

        // The first layout pass after maximize ends presents the same key in a
        // band state: the border layer must be gone from that pass's set.
        assert!(plan.replace(
            &presentation,
            &[surface(
                window_key,
                BackdropState::Focus,
                Rect::new(0.0, 25.0, 500.0, 400.0),
            )],
        ));
        assert!(
            plan.iter()
                .all(|(_, layer)| layer.surface.state != BackdropState::Maximized),
            "the maximized border layer must disappear as soon as the mode ends"
        );

        // A fully empty pass leaves no layer at all.
        assert!(plan.replace(&presentation, &[]));
        assert!(plan.is_empty());
    }

    #[test]
    fn the_maximized_border_is_a_band_layer_above_the_panel_frame() {
        // The real window is inset by the ring, so its border layer is larger
        // than the window and the window never covers it (ADR-0038 §6).
        let presentation = BackdropPresentationSpec::default();
        let visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
        let window = spool_domain::maximize_target_rect(visible, 6.0);
        let mut plan = UnderlayPlan::default();
        assert!(plan.replace(
            &presentation,
            &[surface(
                BackdropSurfaceKey::Window(WindowId(7)),
                BackdropState::Maximized,
                visible,
            )],
        ));
        assert_eq!(plan.len(), 1, "maximized is an Underlay band now");
        let border = plan.iter().next().map(|(_, layer)| layer).unwrap();
        assert_eq!(border.surface.state, BackdropState::Maximized);
        assert_eq!(border.surface.rect, visible);
        assert!(border.style.border.is_some());
        assert!(border.style.background.is_none());
        assert!(
            border.surface.rect.contains_rect(window)
                && border.surface.rect.size.width > window.size.width
                && border.surface.rect.size.height > window.size.height,
            "the border layer must not be fully covered by the window"
        );
        assert_eq!(
            panel_frame(&plan, &empty_handles()),
            Some(visible),
            "the panel covers the ring"
        );
        assert!(
            presentation
                .overlay_paint(BackdropState::Maximized)
                .is_none(),
            "the Floating overlay no longer draws maximized"
        );
    }

    #[test]
    fn every_band_state_shares_one_panel_level_and_behavior() {
        // A merged panel has one window level and one collection behaviour, so
        // every Band state must agree on both. The focus state is the panel's
        // declared level; a differing band state would be a visual change this
        // ticket may not make silently.
        let presentation = BackdropPresentationSpec::default();
        for state in BackdropState::ALL {
            let Some(style) = presentation.band_style(state) else {
                continue;
            };
            assert_eq!(
                style.window_level, presentation.focus.window_level,
                "{state:?}"
            );
            assert_eq!(
                style.collection_behavior, presentation.collection_behavior,
                "{state:?}"
            );
        }
    }

    // ---- Handle planning and input shape. ----

    #[test]
    fn the_input_shape_is_exactly_the_handle_rectangles() {
        let mut handles = HandlePlan::default();
        let slot_rect = Rect::new(10.0, 20.0, 24.0, 18.0);
        let split_rect = Rect::new(200.0, 30.0, 8.0, 64.0);
        handles.set_slot(Some(slot(slot_rect)));
        handles.replace_splits(&[placement(SplitOrientation::Horizontal, split_rect)]);
        assert_eq!(handles.input_rects(), vec![slot_rect, split_rect]);

        // A band over the same Space never joins the shape, even though the
        // panel frame must cover it.
        let presentation = BackdropPresentationSpec::default();
        let mut plan = UnderlayPlan::default();
        let band_rect = Rect::new(0.0, 0.0, 1000.0, 800.0);
        plan.replace(&presentation, &[focus(1, band_rect)]);
        assert!(!handles.input_rects().contains(&band_rect));
        assert_eq!(
            panel_frame(&plan, &handles),
            Some(Rect::new(0.0, 0.0, 1000.0, 800.0))
        );
    }

    #[test]
    fn no_handles_produce_no_input_rectangles() {
        let mut handles = HandlePlan::default();
        assert!(handles.is_empty());
        assert_eq!(handles.input_rects(), Vec::new());
        assert!(handles.set_slot(Some(slot(Rect::new(0.0, 0.0, 24.0, 18.0)))));
        assert!(!handles.set_slot(Some(slot(Rect::new(0.0, 0.0, 24.0, 18.0)))));
        assert_eq!(handles.handle_count(), 1);
        let mut clears = HandlePlan::default();
        clears.set_slot(Some(slot(Rect::new(0.0, 0.0, 24.0, 18.0))));
        clears.set_slot(None);
        assert!(clears.is_empty());
        assert_eq!(clears.input_rects(), Vec::new());
    }

    #[test]
    fn an_unchanged_split_set_reuses_every_layer() {
        let mut handles = HandlePlan::default();
        let split = placement(SplitOrientation::Vertical, Rect::new(10.0, 10.0, 64.0, 8.0));
        assert!(handles.replace_splits(std::slice::from_ref(&split)));
        assert!(!handles.replace_splits(std::slice::from_ref(&split)));
        assert_eq!(handles.handle_count(), 1);
    }

    #[test]
    fn a_handle_outside_every_band_expands_the_panel_frame() {
        let presentation = BackdropPresentationSpec::default();
        let mut plan = UnderlayPlan::default();
        plan.replace(
            &presentation,
            &[focus(1, Rect::new(100.0, 100.0, 200.0, 100.0))],
        );
        let mut handles = HandlePlan::default();
        handles.set_slot(Some(slot(Rect::new(500.0, 400.0, 24.0, 18.0))));
        assert_eq!(
            panel_frame(&plan, &handles),
            Some(Rect::new(100.0, 100.0, 424.0, 318.0)),
            "the panel must grow to draw a handle that no band contains"
        );

        // A Space with only handles still needs a panel; without either, none.
        let mut handles_only = HandlePlan::default();
        handles_only.set_slot(Some(slot(Rect::new(5.0, 6.0, 24.0, 18.0))));
        assert_eq!(
            panel_frame(&UnderlayPlan::default(), &handles_only),
            Some(Rect::new(5.0, 6.0, 24.0, 18.0))
        );
        assert_eq!(
            panel_frame(&UnderlayPlan::default(), &HandlePlan::default()),
            None
        );
    }

    #[test]
    fn handle_layers_sit_above_every_band_layer() {
        let presentation = InteractionPresentationSpec::default();
        assert!(handle_z(0, presentation.handle_layer_z) > 0.0);
        for band_count in 1..5 {
            let last_band_z = (band_count - 1) as f64;
            assert!(
                handle_z(band_count, presentation.handle_layer_z) > last_band_z,
                "{band_count} bands"
            );
        }
    }

    #[test]
    fn the_pill_keeps_the_previous_per_window_geometry() {
        let presentation = InteractionPresentationSpec::default();
        // Vertical boundary: the pill is centred on the handle thickness and
        // its length is half of the 64pt cap.
        assert_eq!(
            split_handle_pill_rect(
                &placement(
                    SplitOrientation::Horizontal,
                    Rect::new(496.0, 368.0, 8.0, 400.0)
                ),
                presentation
            ),
            Rect::new(496.0, 552.0, 8.0, 32.0)
        );
        // Horizontal boundary: the historical x uses the capped 64pt length,
        // not the scaled 32pt thumb.
        assert_eq!(
            split_handle_pill_rect(
                &placement(
                    SplitOrientation::Vertical,
                    Rect::new(468.0, 396.0, 400.0, 8.0)
                ),
                presentation
            ),
            Rect::new(636.0, 396.0, 32.0, 8.0)
        );
        // A short boundary is limited by its own length, not the cap.
        assert_eq!(
            split_handle_pill_rect(
                &placement(
                    SplitOrientation::Horizontal,
                    Rect::new(100.0, 100.0, 8.0, 40.0)
                ),
                presentation
            ),
            Rect::new(100.0, 110.0, 8.0, 20.0)
        );
    }
}
