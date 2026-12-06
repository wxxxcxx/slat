//! The Toast: one transient line of large text on the Overlay panel.
//!
//! [`ToastRegistry`] owns the one Toast an Overlay panel plays. A Toast is a
//! `CATextLayer` that holds the text for the spec's dwell and then fades
//! through a `CAKeyframeAnimation`; the animation's delegate removes the entry
//! and the layer the moment the fade ends, so the panel is back to zero Toast
//! layers without any timer of its own (ADR-0038 §2,
//! `.scratch/toast/spec.md`).
//!
//! Two invariants live here and are enforced by the panel that owns this
//! registry:
//!
//! - A Toast never joins the input shape. It is pure drawing, so a hint in the
//!   middle of the screen cannot swallow a click.
//! - A Toast never counts as a visible decoration. `visible_layer_count`
//!   reports the gesture-driven decorations only; in-flight Toasts are counted
//!   by `active_toast_count`.
//!
//! At most one Toast is in flight per panel (latest wins): a new Toast replaces
//! the previous one instead of queueing behind it, so a fast Space switch run
//! always shows the latest Space and never a backlog.
//!
//! Geometry is written through [`super::place_layer`], the module's single
//! layer-geometry funnel, so the Toast cannot revive the trailing-layer class
//! of bug the overlay was built to avoid.

use super::panel::{place_layer, without_implicit_animations};
use crate::presentation;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSArray, NSNumber, NSRect, NSString};
use objc2_quartz_core::{
    CAAnimation, CAAnimationDelegate, CAKeyframeAnimation, CAMediaTiming, CAMediaTimingFunction,
    CATextLayer, kCAAlignmentCenter, kCAMediaTimingFunctionEaseOut, kCAMediaTimingFunctionLinear,
};
use spool_domain::{BackdropPaint, FocusRingEasing, ToastPresentationSpec, ToastText};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// One in-flight Toast layer plus the delegate that removes it.
struct Toast {
    sequence: u64,
    layer: Retained<CATextLayer>,
    /// The animation delegate, retained here so the (weakly referenced)
    /// delegate stays alive for exactly the Toast's lifetime.
    ///
    /// `play` always fills this in. `None` exists only for the layer-free
    /// registry test, which reproduces the double borrow on the bookkeeping
    /// alone and never schedules an animation (so there is no weak delegate
    /// left dangling).
    _delegate: Option<Retained<ToastDelegate>>,
}

/// Every Toast one Overlay panel currently plays. There is at most one.
///
/// The registry is shared (`Rc<RefCell<..>>`) with the animation delegate, so
/// a fade completion can remove its own entry; the delegate holds a `Weak`
/// reference, so the registry never outlives the panel through it.
pub(crate) struct ToastRegistry {
    current: Option<Toast>,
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
            current: None,
            next_sequence: 1,
        }
    }

    /// How many Toasts are still on screen (holding or fading). Zero or one.
    pub(crate) fn active_count(&self) -> usize {
        usize::from(self.current.is_some())
    }

    /// Drop the Toast and its layer. A global pause, a Space retirement or a
    /// panel rebuild uses this; the fade delegate then finds nothing left.
    pub(crate) fn clear(&mut self) {
        if let Some(toast) = self.current.take() {
            toast.layer.removeFromSuperlayer();
        }
    }

    /// Remove one finished Toast by sequence. Idempotent: a replaced Toast's
    /// delegate may still fire afterwards.
    fn remove_sequence(&mut self, sequence: u64) {
        if self
            .current
            .as_ref()
            .is_some_and(|toast| toast.sequence == sequence)
            && let Some(toast) = self.current.take()
        {
            toast.layer.removeFromSuperlayer();
        }
    }

    /// Retire the in-flight Toast so the new one can replace it (latest wins).
    ///
    /// The sequence is read in its own statement. Written as
    /// `if let Some(previous) = shared.borrow().current.as_ref()…` the
    /// `RefCell` borrow stays alive for the whole body, and the `borrow_mut()`
    /// below panics with "RefCell already borrowed" — which is how the daemon
    /// aborted on the second Toast. Split out of [`Self::play`] so the borrow
    /// discipline has a regression test that needs no AppKit object
    /// (`toast::tests::retiring_an_in_flight_toast_does_not_double_borrow`).
    fn retire_in_flight(shared: &Rc<RefCell<Self>>) {
        let previous = shared.borrow().current.as_ref().map(|toast| toast.sequence);
        if let Some(previous) = previous {
            shared.borrow_mut().remove_sequence(previous);
        }
    }

    /// Play one Toast in `frame` with `text` and the spec's beats.
    ///
    /// Callers already decided that a Toast is owed; this only draws, replaces
    /// the in-flight Toast and schedules the removal.
    pub(crate) fn play(
        shared: &Rc<RefCell<Self>>,
        root: &objc2_quartz_core::CALayer,
        frame: NSRect,
        font_size: f64,
        text: &ToastText,
        spec: &ToastPresentationSpec,
    ) -> Result<(), String> {
        let marker = MainThreadMarker::new()
            .ok_or_else(|| "toasts must be played on the AppKit main thread".to_string())?;
        Self::retire_in_flight(shared);

        let brush = presentation::backdrop_color(BackdropPaint {
            color: spec.color,
            alpha: 1.0,
        })
        .CGColor();
        let layer = CATextLayer::new();
        without_implicit_animations(|| {
            place_layer(&layer, frame);
            // SAFETY: the value is an `NSString`, which is what the layer's
            // `string` property accepts (a plain string or an attributed
            // string).
            unsafe {
                layer.setString(Some(&any_text(&text.layer_string())));
            }
            layer.setFontSize(font_size);
            layer.setAlignmentMode(unsafe { kCAAlignmentCenter });
            layer.setWrapped(true);
            layer.setForegroundColor(Some(&brush));
            // The model value is the end state: when the fade's animation is
            // gone the Toast is fully transparent, and the delegate has already
            // removed it from the panel.
            layer.setOpacity(0.0);
        });

        let sequence = {
            let registry = shared.borrow();
            registry.next_sequence
        };
        let delegate = ToastDelegate::new(marker, Rc::downgrade(shared), sequence);
        let fade = fade_animation(spec);
        fade.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        layer.addAnimation_forKey(&fade, Some(&NSString::from_str("toastFade")));
        root.addSublayer(&layer);

        shared.borrow_mut().next_sequence = sequence.saturating_add(1);
        shared.borrow_mut().current = Some(Toast {
            sequence,
            layer,
            _delegate: Some(delegate),
        });
        Ok(())
    }
}

/// The lifetime animation every Toast plays: hold at full opacity for the
/// configured dwell, then fade to fully transparent. The delegate fires when
/// the animation stops and removes the layer.
fn fade_animation(spec: &ToastPresentationSpec) -> Retained<CAKeyframeAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    animation.setDuration(spec.lifetime_seconds().max(0.0));
    let values = NSArray::from_retained_slice(&[any_object(1.0), any_object(1.0), any_object(0.0)]);
    let hold = spec.hold_fraction();
    let key_times = NSArray::from_retained_slice(&[
        NSNumber::numberWithDouble(0.0),
        NSNumber::numberWithDouble(hold),
        NSNumber::numberWithDouble(1.0),
    ]);
    // SAFETY: the values are `NSNumber`s and the key times are `NSNumber`s,
    // which is what Key-Value Coding and `keyTimes` expect for a scalar layer
    // property such as `opacity`.
    unsafe {
        animation.setValues(Some(&values));
    }
    animation.setKeyTimes(Some(&key_times));
    // The hold segment is a constant rate; the fade follows the spec's easing.
    // SAFETY: the constants are framework-provided timing-function names and
    // are valid for the lifetime of the process.
    let (hold_easing, fade_easing) = match spec.easing {
        FocusRingEasing::Linear => unsafe {
            (kCAMediaTimingFunctionLinear, kCAMediaTimingFunctionLinear)
        },
        FocusRingEasing::EaseOut => unsafe {
            (kCAMediaTimingFunctionLinear, kCAMediaTimingFunctionEaseOut)
        },
    };
    let timings = NSArray::from_retained_slice(&[
        CAMediaTimingFunction::functionWithName(hold_easing),
        CAMediaTimingFunction::functionWithName(fade_easing),
    ]);
    animation.setTimingFunctions(Some(&timings));
    animation.setRemovedOnCompletion(true);
    animation
}

fn any_object(value: f64) -> Retained<AnyObject> {
    // SAFETY: `NSNumber` is an `NSObject` and the cast only erases the
    // concrete class; the retained object stays alive through the returned
    // handle.
    unsafe { Retained::cast_unchecked::<AnyObject>(NSNumber::numberWithDouble(value)) }
}

fn any_text(value: &str) -> Retained<AnyObject> {
    // SAFETY: `NSString` is an `NSObject` and the cast only erases the
    // concrete class; the retained object stays alive through the returned
    // handle.
    unsafe { Retained::cast_unchecked::<AnyObject>(NSString::from_str(value)) }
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
        /// is over, so its layer leaves the panel and its registry entry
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

/// The panel-facing half: play one Toast and report the in-flight count.
impl super::window::OverlayWindow {
    /// Play one Toast on this Space's panel.
    ///
    /// The Toast rectangle is the visible frame's top-centre box; the layer
    /// frame goes through the panel's own conversion funnel, so a Toast can
    /// never land on a different origin than a decoration.
    pub(crate) fn play_toast(
        &mut self,
        visible_frame: spool_domain::Rect,
        text: &ToastText,
        spec: &ToastPresentationSpec,
    ) -> Result<(), String> {
        let toast = spec.toast_rect(visible_frame);
        let frame = self.layer_frame(toast);
        let font_size = spec.font_size(visible_frame);
        let shared = Rc::clone(&self.toasts);
        ToastRegistry::play(&shared, &self.root, frame, font_size, text, spec)
    }

    /// Retract the in-flight Toast. Global pause, Space retirement and a
    /// display change use this; the panel stays resident.
    pub(crate) fn clear_toasts(&mut self) {
        self.toasts.borrow_mut().clear();
    }

    /// How many Toasts this panel is playing right now: zero or one.
    pub(super) fn active_toast_count(&self) -> usize {
        self.toasts.borrow().active_count()
    }
}

#[cfg(test)]
mod tests {
    use super::{Toast, ToastRegistry};
    use objc2_quartz_core::CATextLayer;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Record one play in the registry exactly as [`ToastRegistry::play`] does,
    /// minus the drawing: the layer is never attached to a tree and there is no
    /// animation delegate. `RefCell` bookkeeping is all the panic needs, and the
    /// shape keeps these tests off the AppKit main thread (which the libtest
    /// harness does not own) while the sequence book stays the real one.
    fn record_play(shared: &Rc<RefCell<ToastRegistry>>, sequence: u64) {
        shared.borrow_mut().current = Some(Toast {
            sequence,
            layer: CATextLayer::new(),
            _delegate: None,
        });
        shared.borrow_mut().next_sequence = sequence.saturating_add(1);
    }

    #[test]
    fn a_new_registry_plays_no_toast() {
        assert_eq!(
            ToastRegistry::new().active_count(),
            0,
            "idle: no Toast in flight"
        );
    }

    /// The regression the daemon died of: the second Toast read the in-flight
    /// sequence out of an `if let` scrutinee, so the immutable `RefCell` borrow
    /// covered the `borrow_mut()` in the body and aborted with "RefCell already
    /// borrowed".
    ///
    /// `retire_in_flight` is the exact function `play` calls before drawing the
    /// new Toast, so reintroducing the one-line `if let` form there turns this
    /// test red with the same panic message the daemon logged.
    #[test]
    fn retiring_an_in_flight_toast_does_not_double_borrow() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        record_play(&shared, 1);

        // The second Toast's replacement step.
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

    /// Latest wins, three in a row on one registry: each play retires the
    /// previous Toast and the registry still holds at most one.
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

    /// Nothing in flight: the replacement step borrows immutably once, sees
    /// `None` and never calls `borrow_mut` — no panic, no book change.
    #[test]
    fn retiring_with_nothing_in_flight_is_a_no_op() {
        let shared = Rc::new(RefCell::new(ToastRegistry::new()));
        ToastRegistry::retire_in_flight(&shared);
        assert_eq!(shared.borrow().active_count(), 0);
        assert_eq!(shared.borrow().next_sequence, 1);
    }

    /// A replaced Toast's fade delegate may still fire afterwards; it must not
    /// take the newer Toast with it.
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
}
