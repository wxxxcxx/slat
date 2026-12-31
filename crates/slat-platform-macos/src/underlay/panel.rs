use super::animate::{
    ActiveFocusTransition, FocusedSnapshot, clear_cg_color, focus_transition_duration,
    transition_panel_frame,
};
use super::plan::{UnderlayLayer, UnderlayPlan, panel_frame, panel_layer_rect};
use super::types::{UnderlayError, UnderlayLayerFacts, UnderlayPanelAttributes};
use crate::cg;
use crate::interaction_input::{InteractionContentView, ShapeState};
use crate::legacy::{BackdropStyle, BackdropSurface, BackdropSurfaceKey, Rect, SpaceId, WindowId};
use crate::overlay::{place_layer, without_implicit_animations};
use crate::presentation;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSPanel, NSVisualEffectView, NSWindowCollectionBehavior,
    NSWindowLevel, NSWindowStyleMask,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

pub(super) struct UnderlayPanel {
    pub(super) window: Retained<NSPanel>,
    content: Retained<InteractionContentView>,
    root: Retained<CALayer>,
    /// Engine-space union of every drawn band.
    pub(super) frame: Rect,
    /// Kept click-through for life (ADR-0045): the panel owns no interactive
    /// member any more, because both handle kinds live on the Floating Overlay.
    pub(super) shape: Rc<ShapeState>,
    pub(super) layers: BTreeMap<BackdropSurfaceKey, PanelLayer>,
    /// Active engine-space focus transition, used to sample live geometry
    /// without depending on `presentationLayer` across panel resizes.
    active_focus_transition: Option<ActiveFocusTransition>,
    transition_target: Option<(Rect, f64, Rect)>,
    last_now: Option<Instant>,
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
        // Click-through for life (ADR-0045): the panel owns only backdrop
        // bands and the maximized border, so no pixel of it may take a click.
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
            layers: BTreeMap::new(),
            active_focus_transition: None,
            transition_target: None,
            last_now: None,
        })
    }

    pub(super) fn attributes(&self, space: SpaceId) -> UnderlayPanelAttributes {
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
            // The Underlay owns no handle layer and no input shape any more
            // (ADR-0045): both handle kinds moved to the Floating Overlay and
            // this panel is permanently click-through. `handle_layer_count` is
            // a literal zero because the type no longer has a handle member to
            // count; the shape is read off the shared model so a regrown
            // install would still reach the layer checks in
            // `crates/slat-platform-macos/src/layers/checks.rs`.
            handle_layer_count: 0,
            input_shape_rects: self.installed_shape_rects(),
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

    /// Apply the desired band state: drop vanished keys, reuse the layer of
    /// every key that persists, create only genuinely new keys, then resize the
    /// panel.
    ///
    /// The panel never installs an input shape and never stops ignoring mouse
    /// events: after ADR-0045 it owns no interactive member at all, so a click
    /// on a band still reaches the window underneath.
    pub(super) fn apply(&mut self, plan: &UnderlayPlan) -> Result<(), UnderlayError> {
        let now = Instant::now();
        let active_transition = self
            .active_focus_transition
            .filter(|transition| transition.remaining_duration(now).is_some());
        let previous_focused = self
            .layers
            .get(&BackdropSurfaceKey::Focused)
            .map(|layer| Self::snapshot_focused(layer, active_transition, now));
        let retain_shadow_color_for_fade = None;
        self.apply_bands(plan, retain_shadow_color_for_fade)?;
        let mut focused_transition = previous_focused.filter(|snap| {
            self.layers
                .get(&BackdropSurfaceKey::Focused)
                .is_some_and(|layer| {
                    snap.target_changed(
                        layer.surface.rect,
                        layer.surface.corner_radius,
                        layer.style,
                    )
                })
        });
        let Some(frame) = panel_frame(plan) else {
            self.active_focus_transition = None;
            return Err(UnderlayError::Layer(
                "an underlay panel needs at least one member".into(),
            ));
        };
        let has_focused = self.layers.contains_key(&BackdropSurfaceKey::Focused);
        let continuing = (focused_transition.is_none() && has_focused)
            .then_some(active_transition)
            .flatten();
        let target_frame = if let Some(snap) = &focused_transition {
            transition_panel_frame(snap.engine_rect, snap.style, frame)
        } else if let Some(active) = &continuing {
            transition_panel_frame(active.from_rect, active.from_style, frame)
        } else {
            frame
        };
        let frame_changed = target_frame != self.frame;
        CATransaction::begin();
        if frame_changed {
            self.set_frame(target_frame);
        }
        let mut next_transition = continuing;
        for (key, layer) in self.layers.iter_mut() {
            if *key != BackdropSurfaceKey::Focused {
                Self::place_rect(layer, layer.surface.rect, self.frame);
                continue;
            }
            let anim = if let Some(snap) = focused_transition.take() {
                Some((snap, focus_transition_duration()))
            } else if let Some(active) = continuing.filter(|_| frame_changed)
                && let Some(remaining) = active.remaining_duration(now)
            {
                Some((Self::snapshot_focused(layer, Some(active), now), remaining))
            } else {
                None
            };
            if let Some((snap, duration)) = anim {
                let transition = ActiveFocusTransition::from_snapshot(
                    &snap,
                    layer.surface.rect,
                    layer.surface.corner_radius,
                    now,
                    duration,
                );
                let (start_rect, start_radius) = transition
                    .sample_at(now)
                    .unwrap_or((layer.surface.rect, layer.surface.corner_radius));
                Self::place_rect(layer, start_rect, self.frame);
                layer.layer.setCornerRadius(start_radius);
                self.transition_target =
                    Some((layer.surface.rect, layer.surface.corner_radius, frame));
                next_transition = Some(transition);
            } else if continuing.is_none() {
                Self::place_rect(layer, layer.surface.rect, self.frame);
            }
        }
        CATransaction::commit();
        self.active_focus_transition = has_focused.then_some(next_transition).flatten();
        if self.active_focus_transition.is_none() {
            self.transition_target = None;
        }
        Ok(())
    }

    /// Sample the active focus transition at `now` and write the layer frame.
    pub(super) fn advance(&mut self, now: Instant) {
        self.last_now = Some(now);
        let Some(active) = self.active_focus_transition else {
            return;
        };
        let sample = active.sample_at(now);
        let Some(key_layer) = self.layers.get_mut(&BackdropSurfaceKey::Focused) else {
            self.active_focus_transition = None;
            return;
        };
        match sample {
            Some((rect, corner)) => {
                without_implicit_animations(|| {
                    Self::place_rect(key_layer, rect, self.frame);
                    key_layer.layer.setCornerRadius(corner);
                });
            }
            None => {
                let target = self.transition_target.take();
                without_implicit_animations(|| {
                    Self::place_rect(key_layer, active.to_rect, self.frame);
                    key_layer.layer.setCornerRadius(active.to_corner_radius);
                });
                if let Some((_, _, target_frame)) = target {
                    if target_frame != self.frame {
                        self.set_frame(target_frame);
                        for layer in self.layers.values_mut() {
                            Self::place_rect(layer, layer.surface.rect, self.frame);
                        }
                    }
                }
                self.active_focus_transition = None;
            }
        }
    }

    pub(super) fn next_deadline(&self, frame: std::time::Duration) -> Option<Instant> {
        let active = self.active_focus_transition?;
        let end = active.started_at + std::time::Duration::from_secs_f64(active.duration.max(0.0));
        Some(match self.last_now {
            Some(now) => end.min(now + frame),
            None => end,
        })
    }

    fn snapshot_focused(
        layer: &PanelLayer,
        active: Option<ActiveFocusTransition>,
        now: Instant,
    ) -> FocusedSnapshot {
        FocusedSnapshot::capture(
            layer.surface.rect,
            active,
            now,
            layer.style,
            layer.corner_radius,
        )
    }

    fn apply_bands(
        &mut self,
        plan: &UnderlayPlan,
        retain_shadow_color_for_fade: Option<Retained<objc2_core_graphics::CGColor>>,
    ) -> Result<(), UnderlayError> {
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
            let fade_shadow = (*key == BackdropSurfaceKey::Focused)
                .then(|| retain_shadow_color_for_fade.clone())
                .flatten();
            let keep_tint_for_fade = *key == BackdropSurfaceKey::Focused && layer.tint.is_some();
            without_implicit_animations(|| {
                layer.layer.setZPosition(index as f64);
                if let (Some(view), Some(material)) = (&layer.effect_view, entry.style.material) {
                    view.setMaterial(presentation::material(material));
                    view.setBlendingMode(presentation::blending(entry.style.blending));
                    view.setState(presentation::state(entry.style.effect_state));
                }
                Self::apply_style(&mut layer, fade_shadow.as_deref(), keep_tint_for_fade);
            });
            next.insert(*key, layer);
        }
        for (_, leftover) in std::mem::take(&mut self.layers) {
            self.remove_layer(leftover);
        }
        self.layers = next;
        Ok(())
    }

    /// Drop every layer and clear the shape, keeping the window resident.
    pub(crate) fn clear(&mut self) {
        self.active_focus_transition = None;
        self.transition_target = None;
        for (_, layer) in std::mem::take(&mut self.layers) {
            self.remove_layer(layer);
        }
        let _ = self.shape.set_handles(Vec::new());
    }

    /// What this panel's own shape model currently holds installed.
    ///
    /// Reported rather than asserted empty (ADR-0045 §6): the panel installs
    /// nothing today, so the honest number is the model's, and the layer check
    /// fires the moment a member regrows a shape here.
    fn installed_shape_rects(&self) -> Vec<Rect> {
        self.shape.applied()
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
                    .ok_or_else(|| "the band did not create a layer".to_string())?;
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

    fn apply_style(
        layer: &mut PanelLayer,
        fade_shadow_color: Option<&objc2_core_graphics::CGColor>,
        keep_tint_for_fade: bool,
    ) {
        let style = layer.style;
        let corner_radius = layer.surface.corner_radius;
        let glow = style.glow();
        let has_shadow = glow.is_some() || fade_shadow_color.is_some();
        layer.layer.setCornerRadius(corner_radius);
        // A soft glow is a shadow of the stroke; it only draws outside the
        // layer bounds when clipping is off (also kept off while fading out a
        // previous glow so the halo does not clip abruptly).
        layer.layer.setMasksToBounds(!has_shadow);
        match &style.border {
            Some(paint) => {
                let color = presentation::backdrop_color(*paint).CGColor();
                layer.layer.setBorderWidth(style.border_width);
                layer.layer.setBorderColor(Some(&color));
                layer.border_width = style.border_width;
                if let Some((radius, opacity)) = glow {
                    layer.layer.setShadowColor(Some(&color));
                    layer.layer.setShadowOpacity(opacity as f32);
                    layer.layer.setShadowRadius(radius);
                    layer.layer.setShadowOffset(CGSize::new(0.0, 0.0));
                } else {
                    // Retain the previous glow colour while opacity fades to 0
                    // so the halo fades cleanly instead of flashing black.
                    layer.layer.setShadowColor(fade_shadow_color);
                    layer.layer.setShadowOpacity(0.0);
                    layer.layer.setShadowRadius(0.0);
                }
            }
            None => {
                layer.layer.setBorderWidth(0.0);
                layer.layer.setBorderColor(None);
                layer.layer.setShadowColor(fade_shadow_color);
                layer.layer.setShadowOpacity(0.0);
                layer.layer.setShadowRadius(0.0);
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
                tint.setCornerRadius(corner_radius);
                tint.setMasksToBounds(true);
                tint.setBackgroundColor(Some(&presentation::backdrop_color(*paint).CGColor()));
            }
            None if keep_tint_for_fade => {
                if let Some(tint) = &layer.tint {
                    tint.setCornerRadius(corner_radius);
                    tint.setMasksToBounds(true);
                    tint.setBackgroundColor(Some(&clear_cg_color()));
                }
            }
            None => {
                if let Some(tint) = layer.tint.take() {
                    tint.removeFromSuperlayer();
                }
            }
        }
        layer.corner_radius = corner_radius;
    }

    fn place_rect(layer: &mut PanelLayer, engine_rect: Rect, panel: Rect) {
        let rect = panel_layer_rect(engine_rect, panel);
        let frame = NSRect::new(
            NSPoint::new(rect.origin.x, rect.origin.y),
            NSSize::new(rect.size.width, rect.size.height),
        );
        let tint_frame = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(rect.size.width, rect.size.height),
        );
        without_implicit_animations(|| {
            match &layer.effect_view {
                Some(view) => view.setFrame(frame),
                None => layer.layer.setFrame(frame),
            }
            if let Some(tint) = &layer.tint {
                tint.setFrame(tint_frame);
            }
        });
    }

    fn set_frame(&mut self, frame: Rect) {
        self.frame = frame;
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(frame.size.width, frame.size.height),
        );
        self.window
            .setFrame_display(crate::appkit::engine_rect_to_appkit(frame), false);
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
