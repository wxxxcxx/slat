import SpoolKit

/// The "already where it belongs" rule both overlay windows share.
///
/// The 0.3s sync tick now runs the layout pass on every tick, not only when membership changed, so a tiled
/// window the user dragged is pulled back. `LayoutApplier.needsApply` keeps that extra pass free of writes for
/// real windows; this is the same rule for the two overlay windows the pass also redraws. An overlay that is
/// already visible and already sits at the rectangle the pass asked for has nothing to do, and re-running
/// `NSWindow.setFrame` — plus, for a split handle, tearing down and rebuilding its `NSTrackingArea` — three
/// times a second is repaint and tracking-area cost the user never asked for.
///
/// A free function over domain values rather than a method on either window: both need exactly this decision,
/// and neither should own a second copy of it. A domain `Rect` rather than `NSRect` because the two overlay
/// windows compare the frame the pass asked for, not the AppKit frame they store internally.
///
/// Spec: `.scratch/layout-core/spec.md` §4.2, §4.3.
enum OverlayPlacement {

    /// Whether an overlay whose last placed rectangle was `current` has to be placed at `next`.
    ///
    /// `current` is `nil` only for an overlay no pass has placed yet, and a hidden overlay always has to be
    /// placed: `orderFront` is what makes it visible again.
    static func needsPlacing(current: Rect?, isVisible: Bool, next: Rect) -> Bool {
        guard isVisible, let current else { return true }
        return current != next
    }
}
