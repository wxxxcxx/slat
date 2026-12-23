//! Double-buffered snapshot image views with explicit Core Animation opacity
//! transitions.
//!
//! Both slots are permanently pinned to the container via Auto Layout and never
//! leave the subview tree; stacking order switches via `CALayer::zPosition` so
//! Auto Layout constraints stay intact across every swap.
//!
//! Explicit `CABasicAnimation("opacity")` is used instead of implicit
//! `NSAnimationContext` alpha actions so an enclosing
//! `CATransaction::setDisableActions(true)` (used during atomic frame/layout
//! placement in `present`) can never swallow the fade.
//!
//! - Replacing an image places the new image on the bottom slot at full
//!   opacity (`z = 0`) and fades the outgoing image on the top slot (`z = 1`)
//!   from `1.0 -> 0.0` — matching the visual language of stand-in restore
//!   fade-out (`dismiss_with_fade`) and preventing mid-transition bleed.
//! - Installing the first image over frosted glass fades the incoming slot
//!   from `0.0 -> 1.0`.
//! - Removing an image fades the active slot from `1.0 -> 0.0` to reveal the
//!   translucent frosted glass underneath.

use super::helpers::{pin_edges_to_superview, relax_image_view_priorities};
use super::types::SNAPSHOT_IMAGE_SCALING;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSImage, NSImageView, NSView};
use objc2_foundation::{NSNumber, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{
    CAAnimation, CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransaction,
    kCAMediaTimingFunctionEaseOut,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const OPACITY_ANIM_KEY: &str = "spool.snapshot.opacity";

pub(super) struct SnapshotImageBuffer {
    pub(super) container: Retained<NSView>,
    slots: [Retained<NSImageView>; 2],
    active: usize,
    has_image: bool,
    generation: Rc<Cell<u64>>,
}

impl SnapshotImageBuffer {
    pub(super) fn new(marker: MainThreadMarker) -> Self {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let container = NSView::initWithFrame(NSView::alloc(marker), frame);
        container.setWantsLayer(true);

        let slot0 = Self::make_slot(marker, frame);
        let slot1 = Self::make_slot(marker, frame);
        container.addSubview(&slot0);
        container.addSubview(&slot1);
        pin_edges_to_superview(&slot0, &container);
        pin_edges_to_superview(&slot1, &container);

        Self {
            container,
            slots: [slot0, slot1],
            active: 0,
            has_image: false,
            generation: Rc::new(Cell::new(0)),
        }
    }

    fn make_slot(marker: MainThreadMarker, frame: NSRect) -> Retained<NSImageView> {
        let view = NSImageView::initWithFrame(NSImageView::alloc(marker), frame);
        view.setImageScaling(SNAPSHOT_IMAGE_SCALING);
        view.setWantsLayer(true);
        view.setHidden(true);
        view.setAlphaValue(1.0);
        relax_image_view_priorities(&view);
        view
    }

    pub(super) fn active_view(&self) -> &Retained<NSImageView> {
        &self.slots[self.active]
    }

    pub(super) fn has_image(&self) -> bool {
        self.has_image
    }

    /// Install a new snapshot image into the back slot and transition using the
    /// shared fade duration (`0` applies immediately).
    ///
    /// When replacing an existing image, the new image sits underneath at full
    /// opacity (`z = 0`) while the old image on top (`z = 1`) fades out
    /// `1.0 -> 0.0` and is then hidden and cleared. When installing the first
    /// image over frosted glass, the new image fades in `0.0 -> 1.0`.
    pub(super) fn install_image(
        &mut self,
        image: &NSImage,
        duration_ms: u32,
        on_complete: impl FnOnce() + 'static,
    ) {
        let token = self.next_generation();
        let had_image = self.has_image;
        let outgoing_idx = self.active;
        let incoming_idx = 1 - self.active;

        let outgoing = self.slots[outgoing_idx].clone();
        let incoming = self.slots[incoming_idx].clone();

        if duration_ms == 0 {
            reset_slot(&outgoing, true, 0.0, 1.0);
            outgoing.setImage(None);

            incoming.setImage(Some(image));
            reset_slot(&incoming, false, 1.0, 1.0);

            self.active = incoming_idx;
            self.has_image = true;
            on_complete();
            return;
        }

        let duration = f64::from(duration_ms) / 1000.0;
        let generation = Rc::clone(&self.generation);
        let on_complete = RefCell::new(Some(on_complete));

        if had_image {
            // Place the new image underneath at full opacity (`z = 0`) and
            // fade the old image on top (`z = 1`) from `1.0 -> 0.0`.
            incoming.setImage(Some(image));
            reset_slot(&incoming, false, 0.0, 1.0);

            let from_opacity = current_opacity(&outgoing).max(0.0);
            reset_slot(&outgoing, false, 1.0, from_opacity);

            self.active = incoming_idx;
            self.has_image = true;

            let completion_outgoing = outgoing.clone();
            animate_view_opacity(&outgoing, from_opacity, 0.0, duration, move || {
                if generation.get() != token {
                    return;
                }
                reset_slot(&completion_outgoing, true, 0.0, 1.0);
                completion_outgoing.setImage(None);
                if let Some(callback) = on_complete.borrow_mut().take() {
                    callback();
                }
            });
        } else {
            // First image over translucent frosted glass: fade in `0.0 -> 1.0`.
            reset_slot(&outgoing, true, 0.0, 1.0);
            outgoing.setImage(None);

            incoming.setImage(Some(image));
            reset_slot(&incoming, false, 1.0, 0.0);

            self.active = incoming_idx;
            self.has_image = true;

            animate_view_opacity(&incoming, 0.0, 1.0, duration, move || {
                if generation.get() != token {
                    return;
                }
                if let Some(callback) = on_complete.borrow_mut().take() {
                    callback();
                }
            });
        }
    }

    /// Fade out and remove the active snapshot image, revealing the frosted
    /// glass background underneath, using the shared fade duration.
    #[allow(dead_code)]
    pub(super) fn clear_image(&mut self, duration_ms: u32) {
        if !self.has_image {
            return;
        }
        let token = self.next_generation();
        self.has_image = false;

        let active_idx = self.active;
        let idle_idx = 1 - self.active;
        let idle = &self.slots[idle_idx];
        reset_slot(idle, true, 0.0, 1.0);
        idle.setImage(None);

        let outgoing = self.slots[active_idx].clone();
        if duration_ms == 0 {
            reset_slot(&outgoing, true, 0.0, 1.0);
            outgoing.setImage(None);
            return;
        }
        let from_opacity = current_opacity(&outgoing);
        let duration = f64::from(duration_ms) / 1000.0;
        let completion_outgoing = outgoing.clone();
        let generation = Rc::clone(&self.generation);
        animate_view_opacity(&outgoing, from_opacity, 0.0, duration, move || {
            if generation.get() != token {
                return;
            }
            reset_slot(&completion_outgoing, true, 0.0, 1.0);
            completion_outgoing.setImage(None);
        });
    }

    fn next_generation(&self) -> u64 {
        let next = self.generation.get().wrapping_add(1).max(1);
        self.generation.set(next);
        next
    }
}

fn current_opacity(view: &NSView) -> f32 {
    let Some(layer) = view.layer() else {
        return 1.0;
    };
    let in_flight = layer.animationKeys().is_some_and(|keys| !keys.is_empty());
    if in_flight && let Some(presentation) = unsafe { layer.presentationLayer() } {
        return presentation.opacity();
    }
    layer.opacity()
}

fn reset_slot(view: &NSView, hidden: bool, z: f64, opacity: f32) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    if let Some(layer) = view.layer() {
        layer.removeAnimationForKey(&NSString::from_str(OPACITY_ANIM_KEY));
        layer.setZPosition(z);
        layer.setOpacity(opacity);
    }
    view.setHidden(hidden);
    CATransaction::commit();
}

fn animate_view_opacity(
    view: &NSView,
    from: f32,
    to: f32,
    duration: f64,
    on_complete: impl FnOnce() + 'static,
) {
    let Some(layer) = view.layer() else {
        on_complete();
        return;
    };
    let on_complete = RefCell::new(Some(on_complete));
    let completion = RcBlock::new(move || {
        if let Some(callback) = on_complete.borrow_mut().take() {
            callback();
        }
    });
    CATransaction::begin();
    // SAFETY: `completion` is an `RcBlock` retained by Core Animation until
    // the transaction's animations finish on the main thread.
    unsafe {
        CATransaction::setCompletionBlock(Some(&completion));
    }

    CATransaction::begin();
    CATransaction::setDisableActions(true);
    layer.setOpacity(to);
    CATransaction::commit();

    add_opacity_animation(&layer, from, to, duration);
    CATransaction::commit();
}

fn add_opacity_animation(layer: &CALayer, from: f32, to: f32, duration: f64) {
    let animation = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    let from_val = NSNumber::numberWithFloat(from);
    let to_val = NSNumber::numberWithFloat(to);
    unsafe {
        animation.setFromValue(Some(&from_val));
        animation.setToValue(Some(&to_val));
    }
    animation.setDuration(duration);
    let timing = unsafe { CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut) };
    animation.setTimingFunction(Some(&timing));
    animation.setRemovedOnCompletion(true);
    // SAFETY: `CABasicAnimation` is a `CAAnimation` subclass.
    let ca: Retained<CAAnimation> = unsafe { Retained::cast_unchecked(animation) };
    layer.addAnimation_forKey(&ca, Some(&NSString::from_str(OPACITY_ANIM_KEY)));
}
