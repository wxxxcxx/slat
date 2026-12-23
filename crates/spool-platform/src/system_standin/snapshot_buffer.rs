//! Double-buffered snapshot image views with cross-fade transitions.
//!
//! Both slots are permanently pinned to the container via Auto Layout and never
//! leave the subview tree; stacking order switches via `CALayer::zPosition` so
//! Auto Layout constraints stay intact across every swap.
//!
//! - Replacing an image keeps the outgoing slot at full opacity underneath
//!   while the incoming slot fades from `0.0 -> 1.0`, preventing mid-transition
//!   background bleed; the outgoing slot is hidden and cleared on completion.
//! - Removing an image fades the active slot from `1.0 -> 0.0` to reveal the
//!   translucent frosted glass underneath, then hides and clears it.
//! - Duration and timing curve match stand-in restore fade-out
//!   (`standInFadeOutDurationMs` + `kCAMediaTimingFunctionEaseOut`, `0` = instant).

use super::helpers::{pin_edges_to_superview, relax_image_view_priorities};
use super::types::SNAPSHOT_IMAGE_SCALING;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSImage, NSImageView, NSView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CAMediaTimingFunction, kCAMediaTimingFunctionEaseOut};
use std::cell::Cell;
use std::ptr::NonNull;
use std::rc::Rc;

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

    /// Install a new snapshot image into the back slot and cross-fade it over
    /// the current image (or over the frosted glass when no image is shown),
    /// using the shared fade duration (`0` applies immediately).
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
            outgoing.setHidden(true);
            outgoing.setImage(None);
            set_alpha_immediate(&outgoing, 1.0);
            set_z_position(&outgoing, 0.0);

            set_z_position(&incoming, 1.0);
            incoming.setImage(Some(image));
            set_alpha_immediate(&incoming, 1.0);
            incoming.setHidden(false);

            self.active = incoming_idx;
            self.has_image = true;
            on_complete();
            return;
        }

        if had_image {
            // Anchor the outgoing slot at full opacity underneath so the
            // cross-fade never exposes background bleed at 50% progress.
            set_alpha_immediate(&outgoing, 1.0);
            outgoing.setHidden(false);
            set_z_position(&outgoing, 0.0);
        } else {
            outgoing.setHidden(true);
            outgoing.setImage(None);
            set_z_position(&outgoing, 0.0);
        }

        set_z_position(&incoming, 1.0);
        incoming.setImage(Some(image));
        set_alpha_immediate(&incoming, 0.0);
        incoming.setHidden(false);

        self.active = incoming_idx;
        self.has_image = true;

        let generation = Rc::clone(&self.generation);
        let completion_outgoing = outgoing;
        let on_complete = std::cell::RefCell::new(Some(on_complete));
        let completion = RcBlock::new(move || {
            if generation.get() != token {
                return;
            }
            completion_outgoing.setHidden(true);
            completion_outgoing.setImage(None);
            set_alpha_immediate(&completion_outgoing, 1.0);
            if let Some(callback) = on_complete.borrow_mut().take() {
                callback();
            }
        });
        let timing =
            unsafe { CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut) };
        let duration = f64::from(duration_ms) / 1000.0;
        let anim_incoming = incoming;
        NSAnimationContext::runAnimationGroup_completionHandler(
            &RcBlock::new(move |context: NonNull<NSAnimationContext>| {
                let context = unsafe { context.as_ref() };
                context.setDuration(duration);
                context.setTimingFunction(Some(&timing));
                context.setAllowsImplicitAnimation(true);
                anim_incoming.animator().setAlphaValue(1.0);
            }),
            Some(&completion),
        );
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
        idle.setHidden(true);
        idle.setImage(None);
        set_alpha_immediate(idle, 1.0);

        let outgoing = self.slots[active_idx].clone();
        if duration_ms == 0 {
            outgoing.setHidden(true);
            outgoing.setImage(None);
            set_alpha_immediate(&outgoing, 1.0);
            return;
        }
        let completion_outgoing = outgoing.clone();
        let generation = Rc::clone(&self.generation);
        let completion = RcBlock::new(move || {
            if generation.get() != token {
                return;
            }
            completion_outgoing.setHidden(true);
            completion_outgoing.setImage(None);
            set_alpha_immediate(&completion_outgoing, 1.0);
        });
        let timing =
            unsafe { CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut) };
        let duration = f64::from(duration_ms) / 1000.0;
        NSAnimationContext::runAnimationGroup_completionHandler(
            &RcBlock::new(move |context: NonNull<NSAnimationContext>| {
                let context = unsafe { context.as_ref() };
                context.setDuration(duration);
                context.setTimingFunction(Some(&timing));
                context.setAllowsImplicitAnimation(true);
                outgoing.animator().setAlphaValue(0.0);
            }),
            Some(&completion),
        );
    }

    fn next_generation(&self) -> u64 {
        let next = self.generation.get().wrapping_add(1).max(1);
        self.generation.set(next);
        next
    }
}

fn set_z_position(view: &NSView, z: f64) {
    if let Some(layer) = view.layer() {
        layer.setZPosition(z);
    }
}

fn set_alpha_immediate(view: &NSView, alpha: f64) {
    let target = view.retain();
    NSAnimationContext::runAnimationGroup(&RcBlock::new(
        move |context: NonNull<NSAnimationContext>| {
            let context = unsafe { context.as_ref() };
            context.setDuration(0.0);
            context.setAllowsImplicitAnimation(false);
            target.animator().setAlphaValue(alpha);
        },
    ));
}
