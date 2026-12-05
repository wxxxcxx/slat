use super::divider::{line_rect, line_thickness, paint};
use super::plan::{
    HandlePlan, SplitHandleKey, UnderlayLayer, UnderlayPlan, handle_z, panel_frame,
    panel_layer_rect,
};
use super::types::{UnderlayError, UnderlayLayerFacts, UnderlayPanelAttributes};
use crate::cg;
use crate::interaction_input::{self, InteractionContentView, ShapeState};
use crate::overlay::place_layer;
use crate::presentation;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSPanel, NSVisualEffectView, NSWindowCollectionBehavior,
    NSWindowLevel, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction};
use spool_domain::{
    BackdropState, BackdropStyle, BackdropSurface, BackdropSurfaceKey, InteractionPresentationSpec,
    Rect, SpaceId, SplitHandlePlacement, WindowId,
};
use std::collections::BTreeMap;
use std::rc::Rc;

pub(super) struct UnderlayPanel {
    pub(super) window: Retained<NSPanel>,
    content: Retained<InteractionContentView>,
    root: Retained<CALayer>,
    /// Engine-space union of every drawn member (bands and handles).
    pub(super) frame: Rect,
    pub(super) shape: Rc<ShapeState>,
    handles_enabled: bool,
    pub(super) layers: BTreeMap<BackdropSurfaceKey, PanelLayer>,
    splits: BTreeMap<SplitHandleKey, SplitHandlePlacement>,
    pub(super) split_layers: BTreeMap<SplitHandleKey, Retained<CALayer>>,
    /// The `zPosition` divider layers use, recomputed from the band count on
    /// every apply so a vanished band can never leave a divider behind one.
    base_handle_z: f64,
}

/// One drawn band. `effect_view` is set exactly for a material band; its layer
/// is then the effect view's layer instead of a plain root sublayer.
pub(super) struct PanelLayer {
    pub(super) surface: BackdropSurface,
    style: BackdropStyle,
    layer: Retained<CALayer>,
    effect_view: Option<Retained<NSVisualEffectView>>,
    tint: Option<Retained<CALayer>>,
    pub(super) corner_radius: f64,
    pub(super) border_width: f64,
}

impl UnderlayPanel {
    pub(super) fn new(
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
        window.setFrame_display(crate::appkit::engine_rect_to_appkit(frame), false);
        Ok(Self {
            window,
            content,
            root,
            frame,
            shape,
            handles_enabled,
            layers: BTreeMap::new(),
            splits: BTreeMap::new(),
            split_layers: BTreeMap::new(),
            base_handle_z: 0.0,
        })
    }

    pub(super) fn attributes(
        &self,
        space: SpaceId,
        handles_enabled: bool,
    ) -> UnderlayPanelAttributes {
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
                    cg::window_by_id(WindowId(window_number as u32))
                        .ok()
                        .flatten()
                        .map(|window| window.is_on_screen)
                })
                .flatten(),
        }
    }

    pub(super) fn handle_layer_count(&self) -> usize {
        self.split_layers.len()
    }

    /// Apply the desired band and handle state: drop vanished keys, reuse the
    /// layer of every key that persists, create only genuinely new keys, then
    /// resize the panel and install the shape.
    pub(super) fn apply(
        &mut self,
        plan: &UnderlayPlan,
        handles: &HandlePlan,
        presentation: InteractionPresentationSpec,
        handles_enabled: bool,
    ) -> Result<(), UnderlayError> {
        self.handles_enabled = handles_enabled;
        self.apply_bands(plan)?;
        // Handle layers sit above every band layer. Band layers use their index
        // as `zPosition`, so the handle offset is added to the band count.
        self.base_handle_z = handle_z(self.layers.len(), presentation.handle_layer_z);
        self.apply_handles(handles)?;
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
            self.style_handles(presentation);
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
                view.setMaterial(presentation::material(material));
                view.setBlendingMode(presentation::blending(entry.style.blending));
                view.setState(presentation::state(entry.style.effect_state));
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

    fn apply_handles(&mut self, handles: &HandlePlan) -> Result<(), UnderlayError> {
        let z = self.base_handle_z;
        // Split Handles: same reuse rules as bands, keyed by the boundary. The
        // Slot Drag Handle is not a member here: it lives in the Floating
        // Overlay with its hover-gated input shape (ADR-0043, ticket 02).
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
                let layer = interaction_input::divider_line_layer(z);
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

    /// Paint the three states from the spec and the divider's own state. An
    /// `Idle` divider keeps its layer resident with `opacity == 0` instead of
    /// being ordered out, so a Space switch never rebuilds the divider set
    /// (ADR-0028). No implicit fade competes with the hover machine's timing.
    fn style_handles(&self, presentation: InteractionPresentationSpec) {
        let divider = presentation.split_divider;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for (key, placement) in &self.splits {
            let Some(layer) = self.split_layers.get(key) else {
                continue;
            };
            let drawn = paint(placement.state, divider);
            layer.setBackgroundColor(Some(
                &presentation::color(divider.color)
                    .colorWithAlphaComponent(drawn.alpha)
                    .CGColor(),
            ));
            // A line reads as a rounded seam: the round cap is half its width.
            layer.setCornerRadius(line_thickness(placement, divider) / 2.0);
            layer.setOpacity(if drawn.visible { 1.0 } else { 0.0 });
        }
        CATransaction::commit();
    }

    fn place_handles(&self, presentation: InteractionPresentationSpec) {
        if !self.handles_enabled {
            return;
        }
        let divider = presentation.split_divider;
        for (key, placement) in &self.splits {
            if let Some(layer) = self.split_layers.get(key) {
                place_layer(layer, self.layer_frame(line_rect(placement, divider)));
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
        for (_, layer) in std::mem::take(&mut self.split_layers) {
            layer.removeFromSuperlayer();
        }
        self.splits.clear();
        if self.handles_enabled {
            let _ = self.shape.set_handles(Vec::new());
        }
    }

    /// Input is unavailable: stop drawing handles and let every click through.
    pub(super) fn disable_handles(&mut self) {
        self.handles_enabled = false;
        for (_, layer) in std::mem::take(&mut self.split_layers) {
            layer.removeFromSuperlayer();
        }
        self.splits.clear();
        self.window.setIgnoresMouseEvents(true);
    }

    pub(super) fn focus_layer(&self) -> Option<&PanelLayer> {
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
                view.setMaterial(presentation::material(material));
                view.setBlendingMode(presentation::blending(entry.style.blending));
                view.setState(presentation::state(entry.style.effect_state));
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
                    .setBorderColor(Some(&presentation::backdrop_color(*paint).CGColor()));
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
                tint.setBackgroundColor(Some(&presentation::backdrop_color(*paint).CGColor()));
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
            .setFrame_display(crate::appkit::engine_rect_to_appkit(frame), true);
        self.content.setFrame(bounds);
        place_layer(&self.root, bounds);
    }

    pub(super) fn hide(&self) {
        self.window.orderOut(None);
    }

    /// The binding moment: only called while this panel's own Space is visible.
    pub(super) fn order_in(&self) {
        self.window.orderFrontRegardless();
    }
}

impl Drop for UnderlayPanel {
    fn drop(&mut self) {
        self.window.orderOut(None);
    }
}
