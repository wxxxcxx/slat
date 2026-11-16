//! AppKit focus-bubble adapter. All Apple objects stay inside this module.

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
    NSWindowLevel, NSWindowStyleMask,
};
use objc2_foundation::NSRect;
use spool_domain::{
    FocusBackdropPlacement, FocusBackdropPresentationSpec, FocusBackdropPresenting, Rect, SpaceId,
    needs_placement,
};
use std::collections::BTreeMap;

/// Main-thread-owned AppKit windows, lazily allocated and reused per Space.
pub struct SystemFocusBackdrop {
    marker: MainThreadMarker,
    presentation: FocusBackdropPresentationSpec,
    windows: BTreeMap<SpaceId, FocusBackdropWindow>,
    active_space: Option<SpaceId>,
}

struct FocusBackdropWindow {
    window: objc2::rc::Retained<NSWindow>,
    effect: objc2::rc::Retained<NSVisualEffectView>,
    placed_rect: Option<Rect>,
}

impl SystemFocusBackdrop {
    pub fn new(presentation: FocusBackdropPresentationSpec) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "focus backdrop must be created on the AppKit main thread".to_string()
        })?;
        Ok(Self {
            marker,
            presentation,
            windows: BTreeMap::new(),
            active_space: None,
        })
    }

    fn active_window(&self) -> Option<&FocusBackdropWindow> {
        self.active_space.and_then(|space| self.windows.get(&space))
    }

    pub fn window_number(&self) -> isize {
        self.active_window()
            .map(|window| window.window.windowNumber())
            .unwrap_or_default()
    }

    pub fn frame(&self) -> Rect {
        self.active_window()
            .map(|window| appkit_rect_to_engine(window.window.frame()))
            .unwrap_or_else(|| Rect::new(0.0, 0.0, 0.0, 0.0))
    }

    pub fn level(&self) -> NSWindowLevel {
        self.active_window()
            .map(|window| window.window.level())
            .unwrap_or_else(|| super::presentation::window_level(self.presentation.window_level))
    }

    pub fn is_visible(&self) -> bool {
        self.active_window()
            .is_some_and(|window| window.window.isVisible())
    }

    pub fn collection_behavior(&self) -> NSWindowCollectionBehavior {
        self.active_window()
            .map(|window| window.window.collectionBehavior())
            .unwrap_or_else(|| super::presentation::behavior(self.presentation.collection_behavior))
    }

    pub fn corner_radius(&self) -> f64 {
        self.active_window()
            .and_then(|window| window.effect.layer())
            .map(|layer| layer.cornerRadius())
            .unwrap_or(0.0)
    }

    pub fn border_width(&self) -> f64 {
        self.active_window()
            .and_then(|window| window.effect.layer())
            .map(|layer| layer.borderWidth())
            .unwrap_or(0.0)
    }

    fn window_for_space(&mut self, space: SpaceId) -> &mut FocusBackdropWindow {
        self.windows.entry(space).or_insert_with(|| {
            let presentation = self.presentation;
            FocusBackdropWindow::new(self.marker, presentation)
        })
    }
}

impl FocusBackdropWindow {
    fn new(marker: MainThreadMarker, presentation: FocusBackdropPresentationSpec) -> Self {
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
        window.setLevel(super::presentation::window_level(presentation.window_level));
        window.setCollectionBehavior(super::presentation::behavior(
            presentation.collection_behavior,
        ));

        let effect = NSVisualEffectView::initWithFrame(
            NSVisualEffectView::alloc(marker),
            NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                objc2_foundation::NSSize::new(1.0, 1.0),
            ),
        );
        effect.setMaterial(super::presentation::material(presentation.material));
        effect.setBlendingMode(super::presentation::blending(presentation.blending));
        effect.setState(super::presentation::state(presentation.state));
        effect.setWantsLayer(true);
        if let Some(layer) = effect.layer() {
            layer.setMasksToBounds(true);
            layer.setBorderWidth(presentation.border_width);
            let border_color = super::presentation::color(presentation.border_color);
            layer.setBorderColor(Some(&border_color.CGColor()));
        }
        window.setContentView(Some(&effect));

        Self {
            window,
            effect,
            placed_rect: None,
        }
    }

    fn present(&mut self, placement: FocusBackdropPlacement) {
        if !needs_placement(
            self.placed_rect,
            self.window.isVisible(),
            placement.bubble_rect,
        ) {
            return;
        }
        self.placed_rect = Some(placement.bubble_rect);
        if let Some(layer) = self.effect.layer() {
            layer.setCornerRadius(placement.corner_radius);
        }
        self.window
            .setFrame_display(engine_rect_to_appkit(placement.bubble_rect), true);
        self.window.orderFront(None);
    }

    fn hide(&mut self) {
        self.window.orderOut(None);
    }
}

impl FocusBackdropPresenting for SystemFocusBackdrop {
    fn present(&mut self, space: Option<SpaceId>, placement: Option<FocusBackdropPlacement>) {
        match (space, placement) {
            (Some(space), Some(placement)) => {
                self.active_space = Some(space);
                self.window_for_space(space).present(placement);
            }
            _ => {
                // Pause/quit hides every retained bubble. A normal Space switch
                // keeps each transient window available for reuse.
                for window in self.windows.values_mut() {
                    window.hide();
                }
            }
        }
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
    let marker = MainThreadMarker::new().expect("focus backdrop reads displays on the main thread");
    let screens = objc2_app_kit::NSScreen::screens(marker);
    let frame = screens.objectAtIndex(0).frame();
    frame.origin.y + frame.size.height
}
