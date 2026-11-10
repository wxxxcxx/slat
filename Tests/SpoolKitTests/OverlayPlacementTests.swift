import Testing
import SpoolKit
@testable import SpoolCore

/// Tests for "an overlay that did not move is not redrawn".
///
/// Tracing:
/// - `Sources/SpoolCore/UI/OverlayPlacement.swift` — `needsPlacing`, now consulted by
///   `SplitHandleOverlay.update(gapRect:)` and `FocusBackdropWindow.update(containerRect:config:…)`.
/// - Why it exists: the 0.3s tick runs the layout pass on every tick (see `SyncTickTests`), and that pass
///   redraws both overlays. Re-placing an unchanged overlay would rebuild a split handle's `NSTrackingArea`
///   three times a second.
///
/// These are pure value comparisons, so nothing here creates an `NSWindow` or touches a desktop.
@Suite("Overlay redraw is skipped when nothing moved")
struct OverlayPlacementTests {

    private static let bubbleRect = Rect(x: 6, y: 6, width: 948, height: 588)

    @Test("an overlay no pass has placed yet is placed")
    func firstPlacementAlwaysRuns() {
        #expect(OverlayPlacement.needsPlacing(current: nil, isVisible: true, next: Self.bubbleRect))
    }

    @Test("a hidden overlay is placed even when its rectangle did not change")
    func hiddenOverlayIsPlaced() {
        // A hidden overlay has been ordered out, so `setFrame` alone would not show it again; the placement
        // path is also what calls `orderFront`.
        #expect(OverlayPlacement.needsPlacing(current: Self.bubbleRect, isVisible: false, next: Self.bubbleRect))
    }

    @Test("a visible overlay already at the requested rectangle is left alone")
    func unchangedVisibleOverlaySkips() {
        #expect(OverlayPlacement.needsPlacing(current: Self.bubbleRect, isVisible: true, next: Self.bubbleRect) == false)
    }

    @Test("a visible overlay moves when the requested rectangle changed")
    func movedOverlayIsPlaced() {
        let moved = Rect(x: 26, y: 6, width: 928, height: 588)

        #expect(OverlayPlacement.needsPlacing(current: Self.bubbleRect, isVisible: true, next: moved))
    }

    @Test("a one-point change is a real move, not rounding to ignore")
    func subPointChangeCounts() {
        // Unlike `LayoutApplier.frameTolerance`, this comparison is exact on purpose: the rects here are values
        // the pass itself produced, not frames Accessibility has rounded, so any difference is a real change.
        let nudged = Rect(
            x: Self.bubbleRect.x + 1,
            y: Self.bubbleRect.y,
            width: Self.bubbleRect.width,
            height: Self.bubbleRect.height
        )

        #expect(OverlayPlacement.needsPlacing(current: Self.bubbleRect, isVisible: true, next: nudged))
    }
}
