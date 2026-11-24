//! AppKit backdrop adapter. All Apple objects stay inside this module.
//!
//! One borderless window per `(Space, surface key)`. Windows are reused across
//! layout passes and Space switches; only a shrinking Known Space set retires
//! them (ADR-0028).

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
    NSWindowLevel, NSWindowStyleMask,
};
use objc2_foundation::NSRect;
use objc2_quartz_core::CALayer;
use spool_domain::{
    BackdropPresentationSpec, BackdropPresenting, BackdropState, BackdropStyle, BackdropSurface,
    BackdropSurfaceKey, Rect, SpaceId, needs_placement,
};
use std::collections::{BTreeMap, BTreeSet};

/// Main-thread-owned AppKit windows, keyed by Space and stable surface key.
pub struct SystemBackdrop {
    marker: MainThreadMarker,
    presentation: BackdropPresentationSpec,
    windows: BTreeMap<(SpaceId, BackdropSurfaceKey), BackdropWindow>,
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
            .map(|window| appkit_rect_to_engine(window.window.frame()))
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
            .map(|(_, window)| super::system_interaction::window_attributes(&window.window, None))
            .collect()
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
            self.active_space = None;
            return;
        };
        self.active_space = Some(space);
        let presentation = self.presentation;
        let marker = self.marker;
        let mut active = BTreeSet::new();
        for surface in surfaces {
            active.insert(surface.key);
            let window = self
                .windows
                .entry((space, surface.key))
                .or_insert_with(|| BackdropWindow::new(marker, presentation.focus.window_level));
            window.present(*surface, presentation);
        }
        for ((window_space, key), window) in self.windows.iter_mut() {
            if *window_space == space && !active.contains(key) {
                window.hide();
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
    }
}

impl BackdropWindow {
    fn new(marker: MainThreadMarker, level: spool_domain::PresentationWindowLevel) -> Self {
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(
                    objc2_foundation::NSPoint::new(0.0, 0.0),
                    objc2_foundation::NSSize::new(1.0, 1.0),
                ),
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

    fn present(&mut self, surface: BackdropSurface, presentation: BackdropPresentationSpec) {
        let style = presentation.surface_style(surface.state);
        self.state = surface.state;
        self.corner_radius = surface.corner_radius;
        self.border_width = style.border_width;
        self.level = super::presentation::window_level(style.window_level);
        self.window.setLevel(self.level);
        self.window
            .setCollectionBehavior(super::presentation::behavior(style.collection_behavior));
        self.set_material(&style);
        self.apply_style(&style, surface.corner_radius);

        if !needs_placement(self.placed_rect, self.window.isVisible(), surface.rect) {
            return;
        }
        self.placed_rect = Some(surface.rect);
        let frame = engine_rect_to_appkit(surface.rect);
        self.window.setFrame_display(frame, true);
        let bounds = NSRect::new(objc2_foundation::NSPoint::new(0.0, 0.0), frame.size);
        self.content.view().setFrame(bounds);
        if let Some(tint) = &self.tint {
            tint.setFrame(bounds);
        }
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
            NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                objc2_foundation::NSSize::new(1.0, 1.0),
            ),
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
            NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                objc2_foundation::NSSize::new(1.0, 1.0),
            ),
        );
        view.setMaterial(super::presentation::material(material));
        view.setBlendingMode(super::presentation::blending(blending));
        view.setState(super::presentation::state(state));
        view.setWantsLayer(true);
        Self::Material(view)
    }
}

fn engine_rect_to_appkit(rect: Rect) -> NSRect {
    let flip_height = primary_display_height();
    NSRect::new(
        objc2_foundation::NSPoint::new(
            rect.origin.x,
            flip_height - rect.origin.y - rect.size.height,
        ),
        objc2_foundation::NSSize::new(rect.size.width, rect.size.height),
    )
}

fn appkit_rect_to_engine(rect: NSRect) -> Rect {
    let flip_height = primary_display_height();
    Rect::new(
        rect.origin.x,
        flip_height - rect.origin.y - rect.size.height,
        rect.size.width,
        rect.size.height,
    )
}

fn primary_display_height() -> f64 {
    let marker =
        MainThreadMarker::new().expect("backdrop geometry reads displays on the main thread");
    let screens = objc2_app_kit::NSScreen::screens(marker);
    let frame = screens.objectAtIndex(0).frame();
    frame.origin.y + frame.size.height
}
