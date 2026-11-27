//! AppKit Underlay adapter. All Apple objects stay inside this module.
//!
//! One transparent `BelowNormal(1)` panel per Space. Every backdrop band is a
//! layer inside that panel; no band owns a child `NSWindow` any more
//! (ADR-0038). Panels are reused across layout passes and Space switches; only
//! a shrinking Known Space set retires them (ADR-0028).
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
    NSBackingStoreType, NSColor, NSView, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
    NSWindowLevel, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{
    BackdropPresentationSpec, BackdropPresenting, BackdropState, BackdropStyle, BackdropSurface,
    BackdropSurfaceKey, Rect, SpaceId,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use super::overlay::{AffinityVerdict, SpaceAffinity, place_layer, visible_spaces, window_spaces};

/// What one Space's underlay should draw: one entry per stable surface key.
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

impl UnderlayPlan {
    /// Replace the plan with `surfaces`. A surface whose state has no band
    /// paint (a Floating `maximized` border or a border-only drag state) does
    /// not produce a layer. Returns whether the layer set actually changed;
    /// unchanged means every key reuses its existing layer.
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

    pub(crate) fn clear(&mut self) -> bool {
        if self.layers.is_empty() {
            return false;
        }
        self.layers.clear();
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

/// The engine-space frame a panel needs: the union of every layer rectangle.
///
/// A union needs no display inventory, so a panel can be built on any display
/// and multi-display origins need no extra lookup. The panel is transparent and
/// ignores the mouse, so covering the gaps between disjoint bands is inert.
pub(crate) fn plan_frame(plan: &UnderlayPlan) -> Option<Rect> {
    let mut surfaces = plan.iter().map(|(_, layer)| layer.surface.rect);
    let first = surfaces.next()?;
    Some(surfaces.fold(first, union))
}

fn union(left: Rect, right: Rect) -> Rect {
    let x = left.origin.x.min(right.origin.x);
    let y = left.origin.y.min(right.origin.y);
    let max_x = (left.origin.x + left.size.width).max(right.origin.x + right.size.width);
    let max_y = (left.origin.y + left.size.height).max(right.origin.y + right.size.height);
    Rect::new(x, y, max_x - x, max_y - y)
}

/// Translate an engine-space band rectangle into the panel's flipped layer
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

/// Panel-level facts for diagnostics and the system probe.
#[derive(Debug, Clone, PartialEq)]
pub struct UnderlayPanelAttributes {
    pub space: SpaceId,
    pub window_number: isize,
    pub frame: Rect,
    pub level: isize,
    pub is_visible: bool,
    pub ignores_mouse_events: bool,
    pub transient: bool,
    pub ignores_cycle: bool,
    pub can_join_all_spaces: bool,
    pub layer_count: usize,
    pub layer_keys: Vec<BackdropSurfaceKey>,
}

/// Main-thread-owned Underlay panels, one per Space.
pub struct SystemUnderlay {
    marker: MainThreadMarker,
    presentation: BackdropPresentationSpec,
    panels: BTreeMap<SpaceId, UnderlayPanel>,
    /// Binding state per panel, kept across a rebuild so a panel that keeps
    /// landing on the wrong Space cannot recreate itself forever.
    affinity: BTreeMap<SpaceId, SpaceAffinity>,
    active_space: Option<SpaceId>,
    /// The last AppKit failure. `BackdropPresenting::present` cannot return an
    /// error, so this makes a failed panel visible instead of silent.
    last_error: Option<String>,
}

struct UnderlayPanel {
    window: objc2::rc::Retained<NSWindow>,
    content: objc2::rc::Retained<NSView>,
    root: objc2::rc::Retained<CALayer>,
    /// Engine-space union of the layers; the window frame is this rectangle.
    frame: Rect,
    plan: UnderlayPlan,
    layers: BTreeMap<BackdropSurfaceKey, PanelLayer>,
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
    pub fn new(presentation: BackdropPresentationSpec) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "underlay panels must be created on the AppKit main thread".to_string()
        })?;
        Ok(Self {
            marker,
            presentation,
            panels: BTreeMap::new(),
            affinity: BTreeMap::new(),
            active_space: None,
            last_error: None,
        })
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

    /// Layers in the active Space's panel.
    pub fn layer_count(&self) -> usize {
        self.active_panel().map_or(0, |panel| panel.layers.len())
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

    /// A band that disappears is gone from the panel but the window stays
    /// resident; a later pass reuses the same panel.
    fn clear_active_panel(&mut self, space: SpaceId) {
        if let Some(panel) = self.panels.get_mut(&space) {
            panel.clear();
            panel.hide();
        }
        let affinity = self.affinity.entry(space).or_default();
        affinity.mark_ordered_out();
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
        let visible = visible_spaces();
        let now = Instant::now();
        for (known, affinity) in self.affinity.iter_mut() {
            affinity.observe(visible.as_ref().map(|spaces| spaces.contains(known)));
        }

        let mut plan = UnderlayPlan::default();
        plan.replace(&self.presentation, surfaces);
        if plan.is_empty() {
            // An empty surface set hides the panel but keeps the window
            // resident, exactly as the per-surface adapter hid its windows.
            self.clear_active_panel(space);
        } else {
            let abandoned_blocked = {
                let affinity = self.affinity.entry(space).or_default();
                affinity.observe(visible.as_ref().map(|spaces| spaces.contains(&space)));
                affinity.is_abandoned()
                    && !affinity.abandon_retry_due(now)
                    && !self.panels.contains_key(&space)
            };
            if !abandoned_blocked {
                if !self.panels.contains_key(&space) {
                    let level =
                        super::presentation::window_level(self.presentation.focus.window_level);
                    let behavior =
                        super::presentation::behavior(self.presentation.collection_behavior);
                    match UnderlayPanel::new(self.marker, &plan, level, behavior) {
                        Ok(panel) => {
                            self.panels.insert(space, panel);
                        }
                        Err(error) => {
                            self.last_error = Some(error);
                        }
                    }
                }
                let update_error = self
                    .panels
                    .get_mut(&space)
                    .and_then(|panel| panel.update(plan).err());
                if let Some(error) = update_error {
                    self.last_error = Some(error);
                }
                let visible_for_space = visible.as_ref().map(|spaces| spaces.contains(&space));
                let rebind = self.apply_affinity(space, visible_for_space, now);
                if rebind {
                    if let Some(panel) = self.panels.remove(&space) {
                        panel.hide();
                    }
                    if let Some(affinity) = self.affinity.get_mut(&space) {
                        affinity.mark_ordered_out();
                    }
                }
            }
        }

        self.hide_other_panels(space, &visible);
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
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
        plan: &UnderlayPlan,
        level: NSWindowLevel,
        behavior: NSWindowCollectionBehavior,
    ) -> Result<Self, String> {
        let Some(frame) = plan_frame(plan) else {
            return Err("an underlay panel needs at least one layer".into());
        };
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setOpaque(false);
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(true);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setLevel(level);
        window.setCollectionBehavior(behavior);
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(frame.size.width, frame.size.height),
        );
        let content = NSView::initWithFrame(NSView::alloc(marker), bounds);
        content.setWantsLayer(true);
        let root = content
            .layer()
            .ok_or_else(|| "the underlay panel did not create a layer".to_string())?;
        place_layer(&root, bounds);
        window.setContentView(Some(&content));
        window.setFrame_display(super::appkit::engine_rect_to_appkit(frame), false);
        let mut panel = Self {
            window,
            content,
            root,
            frame,
            plan: UnderlayPlan::default(),
            layers: BTreeMap::new(),
        };
        panel.update(plan.clone())?;
        Ok(panel)
    }

    pub(crate) fn attributes(&self, space: SpaceId) -> UnderlayPanelAttributes {
        let behavior = self.window.collectionBehavior();
        UnderlayPanelAttributes {
            space,
            window_number: self.window.windowNumber(),
            frame: self.frame,
            level: self.window.level(),
            is_visible: self.window.isVisible(),
            ignores_mouse_events: self.window.ignoresMouseEvents(),
            transient: behavior.contains(NSWindowCollectionBehavior::Transient),
            ignores_cycle: behavior.contains(NSWindowCollectionBehavior::IgnoresCycle),
            can_join_all_spaces: behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
            layer_count: self.layers.len(),
            layer_keys: self.layers.keys().copied().collect(),
        }
    }

    /// Apply a plan to the panel: drop keys that vanished, reuse the layer of
    /// every key that persists, and create only genuinely new keys.
    pub(crate) fn update(&mut self, plan: UnderlayPlan) -> Result<(), String> {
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
                    Self::create_layer(&self.content, &self.root, entry)?
                }
                None => Self::create_layer(&self.content, &self.root, entry)?,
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
        self.plan = plan;

        if let Some(frame) = plan_frame(&self.plan)
            && frame != self.frame
        {
            self.set_frame(frame);
        }
        for layer in self.layers.values_mut() {
            Self::place(layer, self.frame);
        }
        Ok(())
    }

    pub(crate) fn clear(&mut self) {
        for (_, layer) in std::mem::take(&mut self.layers) {
            self.remove_layer(layer);
        }
        self.plan.clear();
    }

    fn focus_layer(&self) -> Option<&PanelLayer> {
        self.layers
            .values()
            .find(|layer| layer.surface.state == BackdropState::Focus)
    }

    fn create_layer(
        content: &NSView,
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

#[cfg(test)]
mod tests {
    use super::{UnderlayPlan, panel_layer_rect, plan_frame, union};
    use spool_domain::{
        BackdropColor, BackdropPresentationSpec, BackdropState, BackdropSurface,
        BackdropSurfaceKey, Rect, WindowId,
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
    fn the_panel_frame_is_the_union_of_its_layers() {
        let presentation = BackdropPresentationSpec::default();
        let mut plan = UnderlayPlan::default();
        assert_eq!(plan_frame(&plan), None);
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
        assert_eq!(plan_frame(&plan), Some(Rect::new(0.0, 10.0, 120.0, 200.0)));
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
}
