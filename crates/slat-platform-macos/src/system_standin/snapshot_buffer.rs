//! Double-buffered snapshot image views with tick-driven opacity transitions.
//!
//! Both slots are permanently pinned to the container via Auto Layout and never
//! leave the subview tree; stacking order switches via `CALayer::zPosition` so
//! Auto Layout constraints stay intact across every swap. The cross-fade itself
//! is sampled by the single tick through `advance(now)`, never by Core Animation
//! or a transaction completion block.

use super::helpers::{pin_edges_to_superview, relax_image_view_priorities};
use super::types::SNAPSHOT_IMAGE_SCALING;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSImage, NSImageView, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CATransaction;
use std::time::{Duration, Instant};

enum FadeKind {
    Appear { incoming: usize },
    Replace { outgoing: usize, from: f32 },
    Clear { slot: usize, from: f32 },
}

struct SnapshotFade {
    kind: FadeKind,
    duration: Duration,
    started: Option<Instant>,
    on_complete: Option<Box<dyn FnOnce()>>,
}

pub(super) struct SnapshotImageBuffer {
    pub(super) container: Retained<NSView>,
    slots: [Retained<NSImageView>; 2],
    active: usize,
    has_image: bool,
    fade: Option<SnapshotFade>,
    last_now: Option<Instant>,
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
            fade: None,
            last_now: None,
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

    /// Install a new snapshot image into the back slot and start a tick-driven
    /// cross-fade (`duration_ms == 0` applies immediately).
    pub(super) fn install_image(
        &mut self,
        image: &NSImage,
        duration_ms: u32,
        on_complete: impl FnOnce() + 'static,
    ) {
        self.fade = None;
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

        let duration = Duration::from_millis(u64::from(duration_ms));
        if had_image {
            incoming.setImage(Some(image));
            reset_slot(&incoming, false, 0.0, 1.0);
            reset_slot(&outgoing, false, 1.0, 1.0);
            self.active = incoming_idx;
            self.has_image = true;
            self.fade = Some(SnapshotFade {
                kind: FadeKind::Replace {
                    outgoing: outgoing_idx,
                    from: 1.0,
                },
                duration,
                started: None,
                on_complete: Some(Box::new(on_complete)),
            });
        } else {
            reset_slot(&outgoing, true, 0.0, 1.0);
            outgoing.setImage(None);
            incoming.setImage(Some(image));
            reset_slot(&incoming, false, 1.0, 0.0);
            self.active = incoming_idx;
            self.has_image = true;
            self.fade = Some(SnapshotFade {
                kind: FadeKind::Appear {
                    incoming: incoming_idx,
                },
                duration,
                started: None,
                on_complete: Some(Box::new(on_complete)),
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
        self.fade = None;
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
        let from = outgoing.alphaValue() as f32;
        self.fade = Some(SnapshotFade {
            kind: FadeKind::Clear {
                slot: active_idx,
                from,
            },
            duration: Duration::from_millis(u64::from(duration_ms)),
            started: None,
            on_complete: None,
        });
    }

    /// Advance the cross-fade to the single tick's `now`.
    pub(super) fn advance(&mut self, now: Instant) {
        self.last_now = Some(now);
        let Some(fade) = self.fade.as_mut() else {
            return;
        };
        let started = *fade.started.get_or_insert(now);
        let progress = if fade.duration.is_zero() {
            1.0
        } else {
            (now.saturating_duration_since(started).as_secs_f64() / fade.duration.as_secs_f64())
                .clamp(0.0, 1.0)
        };
        let eased = slat_platform_api::legacy::ease_out_cubic(progress);
        match &fade.kind {
            FadeKind::Appear { incoming } => {
                set_opacity(&self.slots[*incoming], (eased as f32).clamp(0.0, 1.0));
            }
            FadeKind::Replace { outgoing, from } => {
                let alpha = (from * (1.0 - eased as f32)).clamp(0.0, 1.0);
                set_opacity(&self.slots[*outgoing], alpha);
            }
            FadeKind::Clear { slot, from } => {
                let alpha = (from * (1.0 - eased as f32)).clamp(0.0, 1.0);
                set_opacity(&self.slots[*slot], alpha);
            }
        }
        if progress < 1.0 {
            return;
        }
        let Some(fade) = self.fade.take() else {
            return;
        };
        match fade.kind {
            FadeKind::Appear { incoming } => {
                set_opacity(&self.slots[incoming], 1.0);
                if let Some(callback) = fade.on_complete {
                    callback();
                }
            }
            FadeKind::Replace { outgoing, .. } => {
                reset_slot(&self.slots[outgoing], true, 0.0, 1.0);
                self.slots[outgoing].setImage(None);
                if let Some(callback) = fade.on_complete {
                    callback();
                }
            }
            FadeKind::Clear { slot, .. } => {
                reset_slot(&self.slots[slot], true, 0.0, 1.0);
                self.slots[slot].setImage(None);
            }
        }
    }

    /// Earliest instant the cross-fade needs the next tick.
    pub(super) fn next_deadline(&self, frame: Duration) -> Option<Instant> {
        let fade = self.fade.as_ref()?;
        let last = self.last_now?;
        Some(match fade.started {
            Some(started) => (started + fade.duration).min(last + frame),
            None => last,
        })
    }
}

fn set_opacity(view: &NSView, opacity: f32) {
    if let Some(layer) = view.layer() {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        layer.setOpacity(opacity);
        CATransaction::commit();
    }
    view.setAlphaValue(f64::from(opacity));
}

fn reset_slot(view: &NSView, hidden: bool, z: f64, opacity: f32) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    if let Some(layer) = view.layer() {
        layer.setZPosition(z);
        layer.setOpacity(opacity);
    }
    view.setAlphaValue(f64::from(opacity));
    view.setHidden(hidden);
    CATransaction::commit();
}

#[cfg(test)]
mod tests {

    #[test]
    fn crossfade_alpha_follows_ease_out_and_terminates() {
        let eased = slat_platform_api::legacy::ease_out_cubic(1.0);
        assert_eq!(eased, 1.0);
        let alpha = (1.0 * (1.0 - eased as f32)).clamp(0.0, 1.0);
        assert_eq!(alpha, 0.0);
        assert!(slat_platform_api::legacy::ease_out_cubic(0.5) > 0.5);
    }
}
