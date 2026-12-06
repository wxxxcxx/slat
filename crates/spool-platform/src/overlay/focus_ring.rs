//! The focus ring: a transient glow layer played once per focus change.
//!
//! [`FocusRingRegistry`] owns every in-flight ring of one Overlay panel. A ring
//! is one `CAShapeLayer` (a stroked rounded rectangle plus a matching shadow
//! halo) that fades out through a `CABasicAnimation`; the animation's delegate
//! removes the entry and the layer the moment the fade ends, so the panel is
//! back to zero ring layers without any timer of its own (ADR-0038 §2, ticket
//! 03 of the focus-truth-monocle spec).
//!
//! Two invariants live here and are enforced by the panel that owns this
//! registry:
//!
//! - A ring never joins the input shape. It is pure drawing, so a glow that
//!   covers the window's edge cannot swallow a click meant for that edge.
//! - A ring never counts as a visible decoration. `visible_layer_count`
//!   reports the gesture-driven decorations only; in-flight rings are counted
//!   by `active_focus_ring_count`.
//!
//! Geometry is written through [`super::place_layer`], the module's single
//! layer-geometry funnel, so the focus ring cannot revive the trailing-layer
//! class of bug the overlay was built to avoid.

use super::panel::{place_layer, without_implicit_animations};
use crate::presentation;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{NSNumber, NSRect, NSString};
use objc2_quartz_core::{
    CAAnimation, CAAnimationDelegate, CABasicAnimation, CAMediaTiming, CAMediaTimingFunction,
    CAShapeLayer, kCAMediaTimingFunctionEaseOut, kCAMediaTimingFunctionLinear,
};
use spool_domain::{BackdropPaint, FocusRingEasing, FocusRingPresentationSpec, WindowId};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// How many oldest rings a fresh admission must evict so the panel stays at or
/// below `max` in-flight rings.
///
/// Pure, so the cap rule is a deterministic fact: at `max` rings the oldest
/// sequence is evicted before the new one is drawn, and the newest focus is
/// never the ring that disappears.
pub(crate) fn oldest_sequences_to_evict(sequences: &[u64], max: usize) -> Vec<u64> {
    let overflow = (sequences.len() + 1).saturating_sub(max.max(1));
    sequences
        .iter()
        .copied()
        .take(overflow.min(sequences.len()))
        .collect()
}

/// One in-flight ring layer plus the delegate that removes it.
struct FocusRing {
    sequence: u64,
    window: WindowId,
    layer: Retained<CAShapeLayer>,
    /// The animation delegate, retained here so the (weakly referenced)
    /// delegate stays alive for exactly the ring's lifetime.
    _delegate: Retained<FocusRingDelegate>,
}

/// Every ring one Overlay panel currently plays.
///
/// The registry is shared (`Rc<RefCell<..>>`) with the animation delegates, so
/// a fade completion can remove its own entry; the delegates hold a `Weak`
/// reference, so the registry never outlives the panel through them.
pub(crate) struct FocusRingRegistry {
    rings: Vec<FocusRing>,
    next_sequence: u64,
}

impl Default for FocusRingRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FocusRingRegistry {
    pub(crate) fn new() -> Self {
        Self {
            rings: Vec::new(),
            next_sequence: 1,
        }
    }

    /// How many rings are still on screen (fading or fully painted).
    pub(crate) fn active_count(&self) -> usize {
        self.rings.len()
    }

    /// Drop every ring and its layer. A global pause, a Space retirement or a
    /// panel rebuild uses this; the fade delegates then find nothing left.
    pub(crate) fn clear(&mut self) {
        for ring in self.rings.drain(..) {
            ring.layer.removeFromSuperlayer();
        }
    }

    /// Remove one finished ring by sequence. Idempotent: an evicted ring's
    /// delegate may still fire afterwards.
    fn remove_sequence(&mut self, sequence: u64) {
        if let Some(index) = self.rings.iter().position(|ring| ring.sequence == sequence) {
            let ring = self.rings.remove(index);
            ring.layer.removeFromSuperlayer();
        }
    }

    /// Play one ring around `frame` (the window's layer-space rectangle, already
    /// outset by the spec) with `corner_radius`.
    ///
    /// Callers already decided that a ring is owed; this only draws, caps and
    /// schedules the removal. A second ring for the same window replaces the
    /// first instead of stacking, so the panel can never grow past the cap
    /// because of one repeated window.
    pub(crate) fn play(
        shared: &Rc<RefCell<Self>>,
        root: &objc2_quartz_core::CALayer,
        frame: NSRect,
        corner_radius: f64,
        window: WindowId,
        spec: &FocusRingPresentationSpec,
    ) -> Result<(), String> {
        let marker = MainThreadMarker::new()
            .ok_or_else(|| "focus rings must be played on the AppKit main thread".to_string())?;
        let existing = {
            let registry = shared.borrow();
            registry
                .rings
                .iter()
                .find(|ring| ring.window == window)
                .map(|ring| ring.sequence)
        };
        if let Some(sequence) = existing {
            shared.borrow_mut().remove_sequence(sequence);
        }
        let sequences = shared
            .borrow()
            .rings
            .iter()
            .map(|ring| ring.sequence)
            .collect::<Vec<_>>();
        for sequence in oldest_sequences_to_evict(&sequences, spec.max_concurrent) {
            shared.borrow_mut().remove_sequence(sequence);
        }

        let color = presentation::backdrop_color(BackdropPaint {
            color: spec.color,
            alpha: spec.alpha,
        });
        let brush = color.CGColor();
        let path = rounded_path(frame.size, spec.stroke_width, corner_radius);
        let layer = CAShapeLayer::new();
        without_implicit_animations(|| {
            place_layer(&layer, frame);
            layer.setPath(Some(&path));
            layer.setFillColor(None);
            layer.setStrokeColor(Some(&brush));
            layer.setLineWidth(spec.stroke_width);
            layer.setShadowColor(Some(&brush));
            layer.setShadowOpacity(spec.glow_opacity as f32);
            layer.setShadowRadius(spec.glow_radius);
            layer.setShadowOffset(CGSize::new(0.0, 0.0));
            layer.setShadowPath(Some(&path));
            // The model value is the end state: when the fade's animation is
            // gone the layer is fully transparent, and the delegate has
            // already removed it from the panel.
            layer.setOpacity(0.0);
        });

        let sequence = {
            let registry = shared.borrow();
            registry.next_sequence
        };
        let delegate = FocusRingDelegate::new(marker, Rc::downgrade(shared), sequence);
        let fade = fade_animation(spec);
        fade.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        layer.addAnimation_forKey(&fade, Some(&NSString::from_str("focusRingFade")));
        root.addSublayer(&layer);

        shared.borrow_mut().next_sequence = sequence.saturating_add(1);
        shared.borrow_mut().rings.push(FocusRing {
            sequence,
            window,
            layer,
            _delegate: delegate,
        });
        Ok(())
    }
}

/// The stroked path, in the layer's own coordinate space.
///
/// The stroke is inset by half its width so the outline's outer edge lands on
/// the ring rectangle instead of straddling it; the glow is a shadow, which
/// draws outside the bounds on purpose.
fn rounded_path(
    size: CGSize,
    stroke_width: f64,
    corner_radius: f64,
) -> objc2_core_foundation::CFRetained<CGMutablePath> {
    let inset = stroke_width / 2.0;
    let rect = CGRect::new(
        CGPoint::new(inset, inset),
        CGSize::new(
            (size.width - stroke_width).max(0.0),
            (size.height - stroke_width).max(0.0),
        ),
    );
    let radius = corner_radius.clamp(0.0, rect.size.width.min(rect.size.height) / 2.0);
    let path = CGMutablePath::new();
    // SAFETY: `path` is a fresh mutable path and a null transform means
    // identity; the corner radii are non-negative and clamped to the rect.
    unsafe {
        CGMutablePath::add_rounded_rect(Some(&path), std::ptr::null(), rect, radius, radius);
    }
    path
}

/// The fade-out every ring plays: full ring opacity to fully transparent, then
/// removed (the delegate fires when the animation stops).
fn fade_animation(spec: &FocusRingPresentationSpec) -> Retained<CABasicAnimation> {
    let animation = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    animation.setDuration(spec.duration_seconds().max(0.0));
    let from = any_number(1.0);
    let to = any_number(0.0);
    // SAFETY: the values are `NSNumber`s, which is what Key-Value Coding
    // expects for a scalar layer property such as `opacity`.
    unsafe {
        animation.setFromValue(Some(&from));
        animation.setToValue(Some(&to));
    }
    // SAFETY: the constant is a framework-provided timing-function name and is
    // valid for the lifetime of the process.
    // SAFETY: the constants are framework-provided timing-function names and
    // are valid for the lifetime of the process.
    let timing = match spec.easing {
        FocusRingEasing::Linear => unsafe { kCAMediaTimingFunctionLinear },
        FocusRingEasing::EaseOut => unsafe { kCAMediaTimingFunctionEaseOut },
    };
    animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(timing)));
    animation.setRemovedOnCompletion(true);
    animation
}

fn any_number(value: f64) -> Retained<AnyObject> {
    // SAFETY: `NSNumber` is an `NSObject` and the cast only erases the concrete
    // class; the retained object stays alive through the returned handle.
    unsafe { Retained::cast_unchecked::<AnyObject>(NSNumber::numberWithDouble(value)) }
}

struct FocusRingDelegateIvars {
    registry: Weak<RefCell<FocusRingRegistry>>,
    sequence: u64,
}

define_class!(
    // SAFETY: NSObject supports subclassing, and the class only mutates the
    // registry it was created from, on the main thread.
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = FocusRingDelegateIvars]
    struct FocusRingDelegate;

    unsafe impl NSObjectProtocol for FocusRingDelegate {}

    unsafe impl CAAnimationDelegate for FocusRingDelegate {
        /// The fade ended (or was removed): the ring's lifetime is over, so its
        /// layer leaves the panel and its registry entry disappears.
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

impl FocusRingDelegate {
    fn new(
        marker: MainThreadMarker,
        registry: Weak<RefCell<FocusRingRegistry>>,
        sequence: u64,
    ) -> Retained<Self> {
        let this = Self::alloc(marker).set_ivars(FocusRingDelegateIvars { registry, sequence });
        // SAFETY: `NSObject`'s `init` is the designated initializer for every
        // `NSObject` subclass and returns the same allocated object.
        unsafe { msg_send![super(this), init] }
    }
}

/// The panel-facing half: play one ring and report the in-flight count.
impl super::window::OverlayWindow {
    /// Play one ring around `window_frame` (the live WindowServer rectangle)
    /// with the configured look.
    ///
    /// The ring rectangle is the window expanded by the spec's outset, and the
    /// layer frame goes through the panel's own conversion funnel, so a ring
    /// can never land on a different origin than a decoration.
    pub(crate) fn play_focus_ring(
        &mut self,
        window: WindowId,
        window_frame: spool_domain::Rect,
        corner_radius: f64,
        spec: &FocusRingPresentationSpec,
    ) -> Result<(), String> {
        let ring = spec.ring_rect(window_frame);
        let frame = self.layer_frame(ring);
        let radius = spec.ring_corner_radius(corner_radius);
        let shared = std::rc::Rc::clone(&self.focus_rings);
        FocusRingRegistry::play(&shared, &self.root, frame, radius, window, spec)
    }

    /// Retract every in-flight ring. Global pause, tiling-off and a display
    /// change use this; the panel stays resident.
    pub(crate) fn clear_focus_rings(&mut self) {
        self.focus_rings.borrow_mut().clear();
    }

    /// How many rings this panel is playing right now.
    pub(super) fn active_focus_ring_count(&self) -> usize {
        self.focus_rings.borrow().active_count()
    }
}

#[cfg(test)]
mod tests {
    use super::{FocusRingRegistry, oldest_sequences_to_evict};

    #[test]
    fn a_full_panel_evicts_only_the_oldest_ring() {
        assert_eq!(oldest_sequences_to_evict(&[7, 8, 9], 3), vec![7]);
        assert_eq!(oldest_sequences_to_evict(&[7, 8], 3), Vec::<u64>::new());
        assert_eq!(oldest_sequences_to_evict(&[], 3), Vec::<u64>::new());
    }

    #[test]
    fn an_empty_cap_still_keeps_the_newest_ring() {
        assert_eq!(
            oldest_sequences_to_evict(&[1, 2], 0),
            vec![1, 2],
            "a zero cap must not evict the ring that is being admitted"
        );
    }

    #[test]
    fn a_new_registry_plays_no_ring() {
        assert_eq!(
            FocusRingRegistry::new().active_count(),
            0,
            "idle: no focus ring in flight"
        );
    }
}
