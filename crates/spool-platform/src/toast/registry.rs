//! The Toast registry: owns the active notification cards on one display's
//! resident Toast window.
//!
//! - High-frequency `Info` status hints replace the previous `Info` toast
//!   in-place so rapid Space/ratio switches never spam the screen.
//! - `Success`, `Warning`, and `Error` notifications stack vertically (up to
//!   [`spool_domain::TOAST_MAX_STACK`]) so an error/warning is not immediately
//!   evicted by a casual Space switch.
//! - Each card's Core Animation delegate removes its own view/layer when the
//!   lifetime ends, leaving an idle Toast window completely empty with zero
//!   timers.

use super::card::build_toast_card;
use crate::overlay::engine_layer_frame;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::NSView;
use objc2_foundation::NSString;
use objc2_quartz_core::{CAAnimation, CAAnimationDelegate, CALayer};
use spool_domain::{Rect, Size, TOAST_MAX_STACK, ToastPresentationSpec, ToastText};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// One in-flight Toast card (or layer-only test entry) plus its delegate.
struct Toast {
    sequence: u64,
    replaces_in_place: bool,
    card_size: Size,
    visible_frame: Rect,
    display_frame: Rect,
    spec: ToastPresentationSpec,
    layer: Retained<CALayer>,
    view: Option<Retained<NSView>>,
    _delegate: Option<Retained<ToastDelegate>>,
}

impl Toast {
    fn detach(&self) {
        if let Some(view) = &self.view {
            view.removeFromSuperview();
        } else {
            self.layer.removeFromSuperlayer();
        }
    }
}

/// Active Toasts on one display's Toast window (up to [`TOAST_MAX_STACK`]).
pub(crate) struct ToastRegistry {
    entries: Vec<Toast>,
    next_sequence: u64,
}

impl Default for ToastRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToastRegistry {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_sequence: 1,
        }
    }

    /// How many Toasts are still on screen (holding or fading).
    pub(crate) fn active_count(&self) -> usize {
        self.entries.len()
    }

    /// Drop every active Toast and its view/layer.
    pub(crate) fn clear(&mut self) {
        for toast in self.entries.drain(..) {
            toast.detach();
        }
    }

    /// Remove one finished Toast by sequence and reflow remaining stacked cards.
    /// Idempotent: a replaced Toast's delegate may still fire afterwards.
    fn remove_sequence(&mut self, sequence: u64) {
        let Some(index) = self.entries.iter().position(|t| t.sequence == sequence) else {
            return;
        };
        let removed = self.entries.remove(index);
        removed.detach();
        self.reflow_views();
    }

    /// Reflow stacked native views toward the anchor edge after an eviction or
    /// removal.
    fn reflow_views(&self) {
        let mut stack_offset = 0.0;
        for entry in &self.entries {
            if let Some(view) = &entry.view {
                let rect =
                    entry
                        .spec
                        .toast_rect_for(entry.visible_frame, entry.card_size, stack_offset);
                let frame = engine_layer_frame(rect, entry.display_frame);
                view.setFrame(frame);
            }
            stack_offset += entry.card_size.height + entry.spec.stack_gap;
        }
    }

    /// Retire in-flight replaceable entries before inserting a new Toast.
    ///
    /// Sequences are collected in their own statement so the immutable
    /// `RefCell` borrow ends before `borrow_mut()` runs (preventing the
    /// double-borrow panic regression).
    #[cfg(test)]
    fn retire_in_flight(shared: &Rc<RefCell<Self>>) {
        let previous: Vec<u64> = shared
            .borrow()
            .entries
            .iter()
            .map(|toast| toast.sequence)
            .collect();
        for sequence in previous {
            shared.borrow_mut().remove_sequence(sequence);
        }
    }

    /// Prepare the stack for an incoming Toast:
    /// - if `replaces_in_place` (`Info`), retire any existing replaceable entry;
    /// - enforce the `TOAST_MAX_STACK` cap by evicting the oldest entry.
    fn prepare_slot(shared: &Rc<RefCell<Self>>, replaces_in_place: bool) {
        let to_remove: Vec<u64> = {
            let registry = shared.borrow();
            let mut ids = Vec::new();
            if replaces_in_place {
                for entry in &registry.entries {
                    if entry.replaces_in_place {
                        ids.push(entry.sequence);
                    }
                }
            }
            let remaining = registry.entries.len().saturating_sub(ids.len());
            if remaining >= TOAST_MAX_STACK {
                let overflow = remaining + 1 - TOAST_MAX_STACK;
                let extra: Vec<u64> = registry
                    .entries
                    .iter()
                    .filter(|entry| !ids.contains(&entry.sequence))
                    .take(overflow)
                    .map(|entry| entry.sequence)
                    .collect();
                ids.extend(extra);
            }
            ids
        };
        for sequence in to_remove {
            shared.borrow_mut().remove_sequence(sequence);
        }
    }

    /// Play one native notification card inside `host_view`.
    pub(crate) fn play_card(
        shared: &Rc<RefCell<Self>>,
        host_view: &NSView,
        visible_frame: Rect,
        display_frame: Rect,
        text: &ToastText,
        spec: &ToastPresentationSpec,
    ) -> Result<(), String> {
        let marker = MainThreadMarker::new()
            .ok_or_else(|| "toasts must be played on the AppKit main thread".to_string())?;
        let replaces_in_place = text.replaces_in_place();
        Self::prepare_slot(shared, replaces_in_place);

        let stack_offset: f64 = {
            let registry = shared.borrow();
            registry
                .entries
                .iter()
                .map(|entry| entry.card_size.height + spec.stack_gap)
                .sum()
        };
        let card_size = spec.card_size(text);
        let rect = spec.toast_rect_for(visible_frame, card_size, stack_offset);
        let frame = engine_layer_frame(rect, display_frame);
        let card = build_toast_card(marker, frame, text, spec)?;

        let sequence = {
            let registry = shared.borrow();
            registry.next_sequence
        };
        let delegate = ToastDelegate::new(marker, Rc::downgrade(shared), sequence);
        card.animation
            .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        host_view.addSubview(&card.container);
        card.layer
            .addAnimation_forKey(&card.animation, Some(&NSString::from_str("toastLifetime")));

        let mut registry = shared.borrow_mut();
        registry.next_sequence = sequence.saturating_add(1);
        registry.entries.push(Toast {
            sequence,
            replaces_in_place,
            card_size,
            visible_frame,
            display_frame,
            spec: *spec,
            layer: card.layer,
            view: Some(card.container),
            _delegate: Some(delegate),
        });
        Ok(())
    }
}

struct ToastDelegateIvars {
    registry: Weak<RefCell<ToastRegistry>>,
    sequence: u64,
}

define_class!(
    // SAFETY: NSObject supports subclassing, and the class only mutates the
    // registry it was created from, on the main thread.
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ToastDelegateIvars]
    struct ToastDelegate;

    unsafe impl NSObjectProtocol for ToastDelegate {}

    unsafe impl CAAnimationDelegate for ToastDelegate {
        /// The lifetime ended (or the animation was removed): the Toast's time
        /// is over, so its card leaves the panel and its registry entry
        /// disappears.
        #[unsafe(method(animationDidStop:finished:))]
        fn animation_did_stop(&self, _animation: &CAAnimation, _finished: bool) {
            let Some(registry) = self.ivars().registry.upgrade() else {
                return;
            };
            let sequence = self.ivars().sequence;
            let Ok(mut registry) = registry.try_borrow_mut() else {
                return;
            };
            registry.remove_sequence(sequence);
        }
    }
);

impl ToastDelegate {
    fn new(
        marker: MainThreadMarker,
        registry: Weak<RefCell<ToastRegistry>>,
        sequence: u64,
    ) -> Retained<Self> {
        let this = Self::alloc(marker).set_ivars(ToastDelegateIvars { registry, sequence });
        // SAFETY: `NSObject`'s `init` is the designated initializer for every
        // `NSObject` subclass and returns the same allocated object.
        unsafe { msg_send![super(this), init] }
    }
}

#[cfg(test)]
mod tests {
    use super::{Toast, ToastRegistry};
    use objc2_quartz_core::CALayer;
    use spool_domain::{Rect, Size, TOAST_MAX_STACK, ToastPresentationSpec};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn record_play_kind(
        shared: &Rc<RefCell<ToastRegistry>>,
        sequence: u64,
        replaces_in_place: bool,
    ) {
        let mut registry = shared.borrow_mut();
        registry.entries.push(Toast {
            sequence,
            replaces_in_place,
            card_size: Size::new(220.0, 44.0),
            visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
            display_frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
            spec: ToastPresentationSpec::default(),
            layer: CALayer::new(),
            view: None,
            _delegate: None,
        });
        registry.next_sequence = sequence.saturating_add(1);
    }

    fn record_play(shared: &Rc<RefCell<ToastRegistry>>, sequence: u64) {
        record_play_kind(shared, sequence, true);
    }

    #[test]
    fn a_new_registry_plays_no_toast() {
        assert_eq!(
            ToastRegistry::new().active_count(),
            0,
            "idle: no Toast in flight"
        );
    }

    #[test]
    fn retiring_an_in_flight_toast_does_not_double_borrow() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        record_play(&shared, 1);

        ToastRegistry::retire_in_flight(&shared);

        assert_eq!(
            shared.borrow().active_count(),
            0,
            "the replaced Toast must be gone before the new one is drawn"
        );
        assert!(
            shared.try_borrow_mut().is_ok(),
            "the replacement must not leave a borrow alive past its statement"
        );
    }

    #[test]
    fn three_replacements_in_a_row_keep_one_toast() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        for sequence in 1..=3_u64 {
            record_play(&shared, sequence);
            ToastRegistry::retire_in_flight(&shared);
            assert_eq!(
                shared.borrow().active_count(),
                0,
                "Toast {sequence} replaced"
            );
        }
    }

    #[test]
    fn retiring_with_nothing_in_flight_is_a_no_op() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        ToastRegistry::retire_in_flight(&shared);
        assert_eq!(shared.borrow().active_count(), 0);
        assert_eq!(shared.borrow().next_sequence, 1);
    }

    #[test]
    fn a_late_delegate_for_a_replaced_toast_keeps_the_newer_one() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        record_play(&shared, 2);
        shared.borrow_mut().remove_sequence(1);
        assert_eq!(
            shared.borrow().active_count(),
            1,
            "Toast 2 is still playing"
        );
    }

    #[test]
    fn info_replaces_info_while_warnings_stack_up_to_cap() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        // Warning 1 stays while Info 2 arrives.
        ToastRegistry::prepare_slot(&shared, false);
        record_play_kind(&shared, 1, false);
        ToastRegistry::prepare_slot(&shared, true);
        record_play_kind(&shared, 2, true);
        assert_eq!(shared.borrow().active_count(), 2);

        // Info 3 replaces Info 2 but keeps Warning 1.
        ToastRegistry::prepare_slot(&shared, true);
        record_play_kind(&shared, 3, true);
        assert_eq!(shared.borrow().active_count(), 2);

        // Stacking past TOAST_MAX_STACK evicts the oldest entry.
        for seq in 4..=7_u64 {
            ToastRegistry::prepare_slot(&shared, false);
            record_play_kind(&shared, seq, false);
            assert!(shared.borrow().active_count() <= TOAST_MAX_STACK);
        }
        assert_eq!(shared.borrow().active_count(), TOAST_MAX_STACK);
    }
}
