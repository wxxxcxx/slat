//! AppKit implementation of the StandInPresenter engine port.

use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSColor, NSImage, NSImageScaling, NSImageView,
    NSRunningApplication, NSVisualEffectView, NSWindow, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{
    DisplayAndSpaceReading, Rect, SnapshotTarget, StandIn, StandInContent, StandInPresentationSpec,
    StandInPresenter, WindowId, WindowReading,
};
use std::collections::BTreeMap;
use std::ffi::c_void;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInWindowAttributes {
    pub window_id: WindowId,
    pub level: i64,
    pub transient: bool,
    pub managed: bool,
    pub can_join_all_spaces: bool,
    pub animation_behavior: i64,
    pub has_shadow: bool,
    pub corner_radius: f64,
    pub masks_to_bounds: bool,
    pub stretches_snapshot: bool,
    pub snapshot_fills_bounds: bool,
}

/// Spool-owned stand-ins must never inherit AppKit's automatic orderFront or
/// orderOut animation. External application windows are handled by the AX
/// enhanced-UI write scope instead (ADR-0021).
const STANDIN_ANIMATION_BEHAVIOR: NSWindowAnimationBehavior = NSWindowAnimationBehavior::None;

struct StandInWindow {
    window: Retained<NSWindow>,
    effect_view: Retained<NSVisualEffectView>,
    snapshot_view: Retained<NSImageView>,
    icon_view: Retained<NSImageView>,
}

fn fills_superview_autoresizing_mask() -> NSAutoresizingMaskOptions {
    NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable
}

fn snapshot_frame(bounds: NSRect) -> NSRect {
    bounds
}

fn icon_frame(bounds: NSRect, presentation: StandInPresentationSpec) -> NSRect {
    let icon_side = bounds
        .size
        .width
        .min(bounds.size.height)
        .mul_add(presentation.icon_side_fraction, 0.0)
        .min(presentation.icon_max_side);
    NSRect::new(
        NSPoint::new(
            (bounds.size.width - icon_side) / 2.0,
            (bounds.size.height - icon_side) / 2.0,
        ),
        NSSize::new(icon_side, icon_side),
    )
}

fn configure_effect_layer(layer: &CALayer, corner_radius: f64) {
    layer.setMasksToBounds(true);
    layer.setCornerRadius(corner_radius);
}

pub struct SystemStandInPresenter {
    marker: MainThreadMarker,
    desktop: super::SystemDesktop,
    presentation: StandInPresentationSpec,
    windows: BTreeMap<WindowId, StandInWindow>,
}

impl SystemStandInPresenter {
    pub fn new(
        desktop: super::SystemDesktop,
        presentation: StandInPresentationSpec,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "SystemStandInPresenter must be constructed on the main thread".to_string()
        })?;
        Ok(Self {
            marker,
            desktop,
            presentation,
            windows: BTreeMap::new(),
        })
    }

    pub fn window_attributes(&self, stand_in: StandIn) -> Option<StandInWindowAttributes> {
        let standin = self.windows.get(&stand_in)?;
        let window = &standin.window;
        let behavior = window.collectionBehavior();
        let layer = standin.effect_view.layer();
        Some(StandInWindowAttributes {
            window_id: WindowId(window.windowNumber().max(0) as u32),
            level: window.level() as i64,
            transient: behavior.contains(NSWindowCollectionBehavior::Transient),
            managed: behavior.contains(NSWindowCollectionBehavior::Managed),
            can_join_all_spaces: behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
            animation_behavior: window.animationBehavior().0 as i64,
            has_shadow: window.hasShadow(),
            corner_radius: layer.as_ref().map_or(0.0, |layer| layer.cornerRadius()),
            masks_to_bounds: layer.as_ref().is_some_and(|layer| layer.masksToBounds()),
            stretches_snapshot: standin.snapshot_view.imageScaling()
                == NSImageScaling::ScaleAxesIndependently,
            snapshot_fills_bounds: {
                let frame = standin.snapshot_view.frame();
                let bounds = standin.effect_view.bounds();
                frame.origin.x.abs() < f64::EPSILON
                    && frame.origin.y.abs() < f64::EPSILON
                    && (frame.size.width - bounds.size.width).abs() < f64::EPSILON
                    && (frame.size.height - bounds.size.height).abs() < f64::EPSILON
            },
        })
    }

    pub fn window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        let displays = self.desktop.displays().ok()?;
        let flip_height = displays
            .iter()
            .find(|candidate| candidate.frame.origin.x == 0.0 && candidate.frame.origin.y == 0.0)
            .map(|candidate| candidate.frame.origin.y + candidate.frame.size.height)
            .or_else(|| {
                displays
                    .iter()
                    .find(|display| display.is_active)
                    .or_else(|| displays.first())
                    .map(|display| display.frame.origin.y + display.frame.size.height)
            })?;
        let frame = self.windows.get(&stand_in)?.window.frame();
        Some(Rect::new(
            frame.origin.x,
            flip_height - frame.origin.y - frame.size.height,
            frame.size.width,
            frame.size.height,
        ))
    }

    pub fn presented_count(&self) -> usize {
        self.windows.len()
    }

    fn app_kit_rect(&self, rect: Rect) -> Result<NSRect, String> {
        let displays = self
            .desktop
            .displays()
            .map_err(|error| format!("read displays for stand-in placement: {error}"))?;
        let display = displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first())
            .ok_or_else(|| "no display available for stand-in placement".to_string())?;
        let flip_height = displays
            .iter()
            .find(|candidate| candidate.frame.origin.x == 0.0 && candidate.frame.origin.y == 0.0)
            .map(|candidate| candidate.frame.origin.y + candidate.frame.size.height)
            .unwrap_or(display.frame.origin.y + display.frame.size.height);
        Ok(NSRect::new(
            NSPoint::new(
                rect.origin.x,
                flip_height - rect.origin.y - rect.size.height,
            ),
            NSSize::new(rect.size.width, rect.size.height),
        ))
    }

    fn proxy(&mut self, stand_in: StandIn) -> Result<&mut StandInWindow, String> {
        if !self.windows.contains_key(&stand_in) {
            let window = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(self.marker),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
                    NSWindowStyleMask::Borderless,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            window.setOpaque(false);
            window.setBackgroundColor(Some(&NSColor::clearColor()));
            window.setAnimationBehavior(STANDIN_ANIMATION_BEHAVIOR);
            window.setHasShadow(self.presentation.has_shadow);
            window.setLevel(super::presentation::window_level(
                self.presentation.window_level,
            ));
            window.setCollectionBehavior(super::presentation::behavior(
                self.presentation.collection_behavior,
            ));
            unsafe { window.setReleasedWhenClosed(false) };

            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
            let effect_view =
                NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(self.marker), frame);
            effect_view.setMaterial(super::presentation::material(self.presentation.material));
            effect_view.setBlendingMode(super::presentation::blending(self.presentation.blending));
            effect_view.setState(super::presentation::state(self.presentation.state));
            effect_view.setAutoresizesSubviews(true);
            effect_view.setWantsLayer(true);
            if let Some(layer) = effect_view.layer() {
                configure_effect_layer(&layer, self.presentation.corner_radius);
            }

            let snapshot_view = NSImageView::initWithFrame(NSImageView::alloc(self.marker), frame);
            snapshot_view.setImageScaling(NSImageScaling::ScaleAxesIndependently);
            snapshot_view.setAutoresizingMask(fills_superview_autoresizing_mask());
            let icon_view = NSImageView::initWithFrame(NSImageView::alloc(self.marker), frame);
            icon_view.setAutoresizingMask(fills_superview_autoresizing_mask());
            snapshot_view.setHidden(true);
            effect_view.addSubview(&snapshot_view);
            effect_view.addSubview(&icon_view);
            window.setContentView(Some(&effect_view));

            let pid = self
                .desktop
                .live_window(stand_in)
                .ok()
                .flatten()
                .map(|live| live.window.pid.0)
                .unwrap_or(0);
            if let Some(application) =
                NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                && let Some(icon) = application.icon()
            {
                icon_view.setImage(Some(&icon));
            }

            self.windows.insert(
                stand_in,
                StandInWindow {
                    window,
                    effect_view,
                    snapshot_view,
                    icon_view,
                },
            );
        }
        Ok(self.windows.get_mut(&stand_in).expect("stand-in inserted"))
    }
}

impl StandInPresenter for SystemStandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        let presentation = self.presentation;
        let app_kit_rect = match self.app_kit_rect(rect) {
            Ok(rect) => rect,
            Err(_) => return,
        };
        let Ok(window) = self.proxy(stand_in) else {
            return;
        };
        window.window.setFrame_display(app_kit_rect, true);
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(app_kit_rect.size.width, app_kit_rect.size.height),
        );
        window.effect_view.setFrame(bounds);
        let content_bounds = window.effect_view.bounds();
        if let Some(layer) = window.effect_view.layer() {
            configure_effect_layer(&layer, presentation.corner_radius);
        }
        window
            .snapshot_view
            .setFrame(snapshot_frame(content_bounds));
        window
            .icon_view
            .setFrame(icon_frame(content_bounds, presentation));

        match content {
            StandInContent::Snapshot(Some(screenshot)) => {
                let data = unsafe {
                    NSData::dataWithBytes_length(
                        screenshot.data.as_ptr() as *const c_void,
                        screenshot.data.len(),
                    )
                };
                if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
                    window.snapshot_view.setImage(Some(&image));
                }
                window.snapshot_view.setHidden(false);
            }
            StandInContent::Snapshot(None) => {
                // Keep the last frame while the worker refreshes the proxy. The
                // image is stretched to the new bounds by AppKit.
                window.snapshot_view.setHidden(false);
            }
            StandInContent::IconOnly => {
                window.snapshot_view.setHidden(true);
            }
        }
        window.window.orderFrontRegardless();
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        if let Some(window) = self.windows.remove(&stand_in) {
            window.window.orderOut(None);
        }
    }

    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}

    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
}

#[cfg(test)]
mod tests {
    use super::{
        STANDIN_ANIMATION_BEHAVIOR, StandInPresentationSpec, configure_effect_layer,
        fills_superview_autoresizing_mask, icon_frame, snapshot_frame,
    };
    use objc2_app_kit::{NSAutoresizingMaskOptions, NSWindowAnimationBehavior};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use objc2_quartz_core::CALayer;

    fn assert_rect(actual: NSRect, expected: NSRect) {
        assert!((actual.origin.x - expected.origin.x).abs() < f64::EPSILON);
        assert!((actual.origin.y - expected.origin.y).abs() < f64::EPSILON);
        assert!((actual.size.width - expected.size.width).abs() < f64::EPSILON);
        assert!((actual.size.height - expected.size.height).abs() < f64::EPSILON);
    }

    #[test]
    fn resized_standin_children_follow_content_bounds_without_new_snapshot() {
        let presentation = StandInPresentationSpec::default();
        assert_eq!(
            fills_superview_autoresizing_mask(),
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable
        );

        let initial_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0));
        let initial_icon = icon_frame(initial_bounds, presentation);
        assert_rect(snapshot_frame(initial_bounds), initial_bounds);
        assert_rect(
            initial_icon,
            NSRect::new(NSPoint::new(136.0, 66.0), NSSize::new(48.0, 48.0)),
        );

        let resized_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0));
        let resized_icon = icon_frame(resized_bounds, presentation);
        assert_rect(snapshot_frame(resized_bounds), resized_bounds);
        assert_rect(
            resized_icon,
            NSRect::new(NSPoint::new(376.0, 76.0), NSSize::new(48.0, 48.0)),
        );
    }

    #[test]
    fn effect_layer_keeps_clip_and_corner_radius_after_resize() {
        let layer = CALayer::new();
        configure_effect_layer(&layer, 10.0);
        layer.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(800.0, 200.0),
        ));

        assert!(layer.masksToBounds());
        assert!((layer.cornerRadius() - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn standin_collection_behavior_binds_to_single_space_without_all_spaces() {
        let behavior = super::super::presentation::behavior(
            StandInPresentationSpec::default().collection_behavior,
        );
        assert!(behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::Transient));
        assert!(behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::IgnoresCycle));
        assert!(!behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces));
    }

    #[test]
    fn standin_windows_select_the_explicit_no_animation_behavior() {
        assert_eq!(STANDIN_ANIMATION_BEHAVIOR, NSWindowAnimationBehavior::None);
        assert_ne!(
            STANDIN_ANIMATION_BEHAVIOR,
            NSWindowAnimationBehavior::Default
        );
    }
}
