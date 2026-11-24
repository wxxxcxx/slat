//! AppKit backdrop adapter. All Apple objects stay inside this module.
//!
//! One borderless window per `(Space, surface key)`. Windows are reused across
//! layout passes and Space switches; only a shrinking Known Space set retires
//! them (ADR-0028).
//!
//! A window's Space is fixed by whichever Space is frontmost when it first
//! orders in, and re-ordering never rebinds it (ADR-0024). Every order-in here
//! therefore goes through [`SpaceAffinity`]: only while the window's own Space
//! is visible, with a deferred read that destroys a window found on another
//! Space instead of reusing it.

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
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

use super::overlay::{AffinityVerdict, SpaceAffinity, visible_spaces, window_spaces};

type WindowKey = (SpaceId, BackdropSurfaceKey);

/// Main-thread-owned AppKit windows, keyed by Space and stable surface key.
pub struct SystemBackdrop {
    marker: MainThreadMarker,
    presentation: BackdropPresentationSpec,
    windows: BTreeMap<WindowKey, BackdropWindow>,
    /// Binding state per window key, kept across a rebuild so a surface that
    /// keeps landing on the wrong Space cannot recreate its window forever.
    affinity: BTreeMap<WindowKey, SpaceAffinity>,
    active_space: Option<SpaceId>,
}

struct BackdropWindow {
    window: objc2::rc::Retained<NSWindow>,
    content: BackdropContent,
    tint: Option<objc2::rc::Retained<CALayer>>,
    placed_rect: Option<Rect>,
    state: BackdropState,
    corner_radius: f64,
    border_width: f64,
    level: NSWindowLevel,
}

enum BackdropContent {
    Material(objc2::rc::Retained<NSVisualEffectView>),
    Plain(objc2::rc::Retained<objc2_app_kit::NSView>),
}

impl BackdropContent {
    fn view(&self) -> &objc2_app_kit::NSView {
        match self {
            Self::Material(view) => view,
            Self::Plain(view) => view,
        }
    }

    fn layer(&self) -> Option<objc2::rc::Retained<CALayer>> {
        self.view().layer()
    }

    const fn has_material(&self) -> bool {
        matches!(self, Self::Material(_))
    }
}

impl SystemBackdrop {
    pub fn new(presentation: BackdropPresentationSpec) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "backdrop windows must be created on the AppKit main thread".to_string()
        })?;
        Ok(Self {
            marker,
            presentation,
            windows: BTreeMap::new(),
            affinity: BTreeMap::new(),
            active_space: None,
        })
    }

    fn focus_window(&self) -> Option<&BackdropWindow> {
        let space = self.active_space?;
        self.windows
            .iter()
            .find(|((window_space, _), window)| {
                *window_space == space
                    && window.state == BackdropState::Focus
                    && window.window.isVisible()
            })
            .map(|(_, window)| window)
    }

    pub fn window_number(&self) -> isize {
        self.focus_window()
            .map(|window| window.window.windowNumber())
            .unwrap_or_default()
    }

    pub fn frame(&self) -> Rect {
        self.focus_window()
            .map(|window| super::appkit::appkit_rect_to_engine(window.window.frame()))
            .unwrap_or_else(|| Rect::new(0.0, 0.0, 0.0, 0.0))
    }

    pub fn level(&self) -> NSWindowLevel {
        self.focus_window().map_or_else(
            || super::presentation::window_level(self.presentation.focus.window_level),
            |window| window.level,
        )
    }

    pub fn is_visible(&self) -> bool {
        self.focus_window().is_some()
    }

    pub fn collection_behavior(&self) -> NSWindowCollectionBehavior {
        self.focus_window().map_or_else(
            || super::presentation::behavior(self.presentation.collection_behavior),
            |window| window.window.collectionBehavior(),
        )
    }

    pub fn corner_radius(&self) -> f64 {
        self.focus_window()
            .map_or(0.0, |window| window.corner_radius)
    }

    pub fn border_width(&self) -> f64 {
        self.focus_window()
            .map_or(0.0, |window| window.border_width)
    }

    /// Visible drag-state surfaces of the active Space, for the system probe's
    /// AppKit contract check.
    pub fn drag_surface_attributes(
        &self,
    ) -> Vec<super::system_interaction::InteractionWindowAttributes> {
        let Some(space) = self.active_space else {
            return Vec::new();
        };
        self.windows
            .iter()
            .filter(|((window_space, _), window)| {
                *window_space == space && window.state.is_drag() && window.window.isVisible()
            })
            .map(|(_, window)| super::system_interaction::window_attributes(&window.window))
            .collect()
    }
}

impl SystemBackdrop {
    /// Order a window in only while its own Space is visible; order it out as
    /// soon as that Space is not.
    fn apply_affinity(
        &mut self,
        key: WindowKey,
        visible: Option<bool>,
        now: Instant,
    ) -> Option<AffinityVerdict> {
        let window = self.windows.get_mut(&key)?;
        let window_number = window.window_number();
        let affinity = self.affinity.entry(key).or_default();
        affinity.observe(visible);
        if affinity.must_order_out(visible) {
            window.hide();
            affinity.mark_ordered_out();
        }
        if affinity.may_order_in(visible, now) {
            window.order_in();
            affinity.mark_ordered_in(now);
            return None;
        }
        if !affinity.should_check(now) {
            return None;
        }
        let Some(spaces) = window_spaces(window_number) else {
            return None;
        };
        Some(affinity.resolve(spaces.contains(&key.0), now))
    }
}

impl BackdropPresenting for SystemBackdrop {
    fn present(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        let Some(space) = space else {
            // Global off-switch: pause, Stage Manager, or shutdown. Instances
            // stay allocated so a later Space reuses its windows.
            for window in self.windows.values_mut() {
                window.hide();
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
        let presentation = self.presentation;
        let marker = self.marker;
        let visible_for = |target: SpaceId| visible.as_ref().map(|spaces| spaces.contains(&target));
        // Record the visible set for every known key, including surfaces whose
        // window was destroyed after repeated misbindings: a hidden→visible
        // flip is what starts their next binding round.
        for (key, affinity) in self.affinity.iter_mut() {
            affinity.observe(visible_for(key.0));
        }
        let mut active = BTreeSet::new();
        let mut rebind = Vec::new();
        for surface in surfaces {
            active.insert(surface.key);
            let key = (space, surface.key);
            {
                let affinity = self.affinity.entry(key).or_default();
                affinity.observe(visible_for(space));
                if affinity.is_abandoned()
                    && !affinity.abandon_retry_due(now)
                    && !self.windows.contains_key(&key)
                {
                    // Every binding attempt landed on another Space. Keep the
                    // surface hidden until this Space's visibility flips or
                    // the retry interval elapses.
                    continue;
                }
            }
            let window = self
                .windows
                .entry(key)
                .or_insert_with(|| BackdropWindow::new(marker, presentation.focus.window_level));
            if !window.prepare(surface, presentation) {
                window.hide();
                if let Some(affinity) = self.affinity.get_mut(&key) {
                    affinity.mark_ordered_out();
                }
                continue;
            }
            if let Some(AffinityVerdict::Misbound | AffinityVerdict::Abandoned) =
                self.apply_affinity(key, visible_for(space), now)
            {
                rebind.push(key);
            }
        }
        for key in rebind {
            if let Some(mut window) = self.windows.remove(&key) {
                window.hide();
            }
            if let Some(affinity) = self.affinity.get_mut(&key) {
                affinity.mark_ordered_out();
            }
        }
        // A surface that no longer exists, and any window whose own Space is
        // not visible, must never draw on the visible Space. macOS owns
        // hide/show across Spaces (ADR-0028), but a window bound to the wrong
        // Space is not hidden by that machinery, so enforce it here.
        for (key, window) in self.windows.iter_mut() {
            if key.0 == space && active.contains(&key.1) {
                continue;
            }
            let space_visible = visible_for(key.0);
            if key.0 == space || space_visible == Some(false) {
                window.hide();
                if let Some(affinity) = self.affinity.get_mut(key) {
                    affinity.mark_ordered_out();
                }
            } else if let Some(affinity) = self.affinity.get_mut(key) {
                affinity.observe(space_visible);
                if affinity.must_order_out(space_visible) {
                    window.hide();
                    affinity.mark_ordered_out();
                }
            }
        }
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.windows.retain(|(space, _), window| {
            if spaces.contains(space) {
                return true;
            }
            window.hide();
            false
        });
        self.affinity.retain(|(space, _), _| spaces.contains(space));
    }
}

impl BackdropWindow {
    fn new(marker: MainThreadMarker, level: spool_domain::PresentationWindowLevel) -> Self {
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
        window.setLevel(super::presentation::window_level(level));
        let content = BackdropContent::plain(marker);
        window.setContentView(Some(content.view()));
        Self {
            window,
            content,
            tint: None,
            placed_rect: None,
            state: BackdropState::Focus,
            corner_radius: 0.0,
            border_width: 0.0,
            level: super::presentation::window_level(level),
        }
    }

    /// Apply one surface's style and geometry. Returns false when this layer
    /// has nothing to draw, in which case the caller must hide the window.
    /// Ordering the window in or out stays with the caller's affinity state.
    fn prepare(
        &mut self,
        surface: &BackdropSurface,
        presentation: BackdropPresentationSpec,
    ) -> bool {
        // Drag outlines belong to the Floating overlay; a band surface with no
        // configured material/background/border has nothing to draw here.
        let Some(style) = presentation.band_style(surface.state) else {
            return false;
        };
        self.state = surface.state;
        self.corner_radius = surface.corner_radius;
        self.border_width = style.border_width;
        self.level = super::presentation::window_level(style.window_level);
        self.window.setLevel(self.level);
        self.window
            .setCollectionBehavior(super::presentation::behavior(style.collection_behavior));
        self.set_material(&style);
        self.apply_style(&style, surface.corner_radius);

        if self.placed_rect == Some(surface.rect) {
            return true;
        }
        self.placed_rect = Some(surface.rect);
        let frame = super::appkit::engine_rect_to_appkit(surface.rect);
        self.window.setFrame_display(frame, true);
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
        self.content.view().setFrame(bounds);
        if let Some(tint) = &self.tint {
            tint.setFrame(bounds);
        }
        true
    }

    fn window_number(&self) -> isize {
        self.window.windowNumber()
    }

    /// The binding moment: only called while this window's own Space is
    /// visible.
    fn order_in(&self) {
        self.window.orderFrontRegardless();
    }

    fn set_material(&mut self, style: &BackdropStyle) {
        let want_material = style.material.is_some();
        if self.content.has_material() == want_material {
            return;
        }
        let marker = MainThreadMarker::new().expect("backdrop windows live on the main thread");
        self.content = if let Some(material) = style.material {
            BackdropContent::material(marker, material, style.blending, style.effect_state)
        } else {
            BackdropContent::plain(marker)
        };
        self.tint = None;
        self.window.setContentView(Some(self.content.view()));
        self.placed_rect = None;
    }

    fn apply_style(&mut self, style: &BackdropStyle, corner_radius: f64) {
        let Some(layer) = self.content.layer() else {
            return;
        };
        layer.setCornerRadius(corner_radius);
        layer.setMasksToBounds(true);
        match &style.border {
            Some(paint) => {
                layer.setBorderWidth(style.border_width);
                layer.setBorderColor(Some(&super::presentation::backdrop_color(*paint).CGColor()));
            }
            None => {
                layer.setBorderWidth(0.0);
                layer.setBorderColor(None);
            }
        }
        match &style.background {
            Some(paint) => {
                let tint = self.tint.get_or_insert_with(|| {
                    let tint = CALayer::new();
                    layer.addSublayer(&tint);
                    tint
                });
                tint.setBackgroundColor(Some(
                    &super::presentation::backdrop_color(*paint).CGColor(),
                ));
                tint.setFrame(self.content.view().bounds());
            }
            None => {
                if let Some(tint) = self.tint.take() {
                    tint.removeFromSuperlayer();
                }
            }
        }
    }

    fn hide(&mut self) {
        self.window.orderOut(None);
    }
}

impl BackdropContent {
    fn plain(marker: MainThreadMarker) -> Self {
        let view = objc2_app_kit::NSView::initWithFrame(
            objc2_app_kit::NSView::alloc(marker),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
        );
        view.setWantsLayer(true);
        Self::Plain(view)
    }

    fn material(
        marker: MainThreadMarker,
        material: spool_domain::PresentationMaterial,
        blending: spool_domain::PresentationBlending,
        state: spool_domain::PresentationState,
    ) -> Self {
        let view = NSVisualEffectView::initWithFrame(
            NSVisualEffectView::alloc(marker),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
        );
        view.setMaterial(super::presentation::material(material));
        view.setBlendingMode(super::presentation::blending(blending));
        view.setState(super::presentation::state(state));
        view.setWantsLayer(true);
        Self::Material(view)
    }
}
