//! The active drop target's swap badge (`.scratch/window-drag-redesign/`
//! spec §2.3, scheme A).
//!
//! One Core Animation layer tree the Floating Overlay attaches to the active
//! target's decoration: a centred dark translucent capsule with a hairline
//! light border, holding the `⇄` glyph. Every colour, width and size comes
//! from [`SwapBadgePaint`]; this adapter only maps them onto layers. The badge
//! is pure drawing: it never joins the input shape. Its geometry goes through
//! the module's `place_layer` funnel like every other decoration, so a target
//! that moves under the pointer re-centres in the current frame instead of
//! trailing it.

use super::panel::place_layer;
use crate::presentation;
use crate::presentation_specs::{BackdropOverlayPaint, SwapBadgePaint};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CGPoint, CGSize};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CALayer, CATextLayer, kCAAlignmentCenter};
use slat_platform_api::legacy::BackdropSurfaceKey;
use std::rc::Rc;

/// A `size` centred in a `host` of `host_size`'s dimensions: the origin the
/// centred rect gets. Pure, so the centring is asserted without AppKit.
pub(crate) fn centered_origin(host_size: CGSize, size: (f64, f64)) -> CGPoint {
    let (width, height) = size;
    CGPoint::new(
        (host_size.width - width) / 2.0,
        (host_size.height - height) / 2.0,
    )
}

pub(crate) struct SwapBadgeLayers {
    capsule: Retained<CALayer>,
}

/// One badge bound to the decoration it rides, so a decoration that stops
/// being the active target retires its badge instead of reusing another's.
pub(crate) struct SwapBadge {
    pub(crate) owner: BackdropSurfaceKey,
    pub(crate) layers: SwapBadgeLayers,
}

impl SwapBadge {
    /// Build the capsule and its glyph as one sublayer tree of `host`, centred
    /// in `host_size` at the spec's size.
    pub(crate) fn new(
        owner: BackdropSurfaceKey,
        spec: SwapBadgePaint,
        host: &CALayer,
        host_size: NSSize,
    ) -> Self {
        let capsule = CALayer::new();
        capsule.setBackgroundColor(Some(&presentation::color(spec.fill).CGColor()));
        capsule.setBorderColor(Some(&presentation::color(spec.border).CGColor()));
        capsule.setBorderWidth(spec.border_width);
        capsule.setCornerRadius(spec.corner_radius);
        capsule.setMasksToBounds(true);

        let glyph = CATextLayer::new();
        // SAFETY: `NSString` is what `CATextLayer.string` accepts.
        unsafe {
            let string: Retained<AnyObject> =
                Retained::cast_unchecked::<AnyObject>(NSString::from_str(spec.glyph));
            glyph.setString(Some(&string));
        }
        glyph.setFontSize(spec.glyph_size);
        glyph.setAlignmentMode(unsafe { kCAAlignmentCenter });
        glyph.setWrapped(false);
        glyph.setForegroundColor(Some(&presentation::color(spec.glyph_color).CGColor()));
        glyph.setContentsScale(host.contentsScale().max(1.0));

        host.addSublayer(&capsule);
        let badge = Self {
            owner,
            layers: SwapBadgeLayers { capsule },
        };
        // The glyph fills the capsule, so it is laid out through the same
        // funnel rather than sized by hand.
        let (width, height) = spec.size;
        place_layer(
            &glyph,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height)),
        );
        badge.layers.capsule.addSublayer(&glyph);
        badge.layers.layout(spec, host_size);
        badge
    }
}

impl SwapBadge {
    /// The badge the next presentation keeps: the one already riding `owner`
    /// when the same surface stays the active target (re-laid-out for its new
    /// frame), a fresh one when the active target changed, and none when no
    /// surface asks for a badge. The previous target's badge goes with the
    /// decoration it was attached to.
    pub(crate) fn resolve(
        slot: &mut Option<Rc<Self>>,
        owner: BackdropSurfaceKey,
        paint: BackdropOverlayPaint,
        host: &CALayer,
        host_size: NSSize,
    ) {
        let Some(spec) = paint.swap_badge else {
            *slot = None;
            return;
        };
        let reuse = slot.as_ref().is_some_and(|badge| badge.owner == owner);
        if !reuse {
            *slot = Some(Rc::new(Self::new(owner, spec, host, host_size)));
        }
        // Read the kept badge in its own statement: a borrow held in a
        // conditional scrutinee would outlive the body (the overlay's rule).
        let badge = slot.clone();
        if let Some(badge) = badge {
            badge.layers.layout(spec, host_size);
        }
    }
}

impl SwapBadgeLayers {
    /// Centre the capsule in a host of `host_size`, at the spec's size. The
    /// frame is written through `place_layer`, so no implicit animation trails
    /// a target that moves under the pointer.
    pub(crate) fn layout(&self, spec: SwapBadgePaint, host_size: NSSize) {
        let origin = centered_origin(host_size, spec.size);
        let (width, height) = spec.size;
        place_layer(
            &self.capsule,
            NSRect::new(NSPoint::new(origin.x, origin.y), NSSize::new(width, height)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::centered_origin;
    use crate::presentation_specs::SWAP_BADGE;
    use objc2_core_foundation::CGSize;

    /// The badge carries the two-arrow exchange glyph, not a look-alike.
    #[test]
    fn the_glyph_is_the_two_arrow_exchange() {
        assert_eq!(SWAP_BADGE.glyph, "\u{21c4}");
        assert_eq!(SWAP_BADGE.glyph.chars().count(), 1);
    }

    /// The capsule is centred in its host whatever the host or capsule size,
    /// so the badge reads on a narrow and on a wide target alike.
    #[test]
    fn the_capsule_is_centred_in_its_host() {
        for (host, _) in [(100.0, 50.0), (400.0, 300.0), (41.0, 25.0)] {
            let origin = centered_origin(CGSize::new(host, 50.0), SWAP_BADGE.size);
            let (width, height) = SWAP_BADGE.size;
            assert!((origin.x + width / 2.0 - host / 2.0).abs() < 1e-9);
            assert!((origin.y + height / 2.0 - 25.0).abs() < 1e-9);
        }
        // A host exactly the capsule's size puts it at the origin.
        let (width, height) = SWAP_BADGE.size;
        let exact = centered_origin(CGSize::new(width, height), SWAP_BADGE.size);
        assert_eq!((exact.x, exact.y), (0.0, 0.0));
    }
}
