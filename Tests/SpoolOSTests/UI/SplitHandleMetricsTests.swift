import AppKit
import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

/// Split handles are their own visual/hit bounds, not the whole Gap. These tests pin the width arithmetic at the
/// two boundaries that matter: a normal gap and a zero gap that makes the pill straddle the window edges.
@Suite("Split handle metrics")
struct SplitHandleMetricsTests {

    @Test("a horizontal handle is centered in the gap and capped at 48 points")
    func horizontalHandleUsesGapCenter() {
        let left = Rect(x: 0, y: 0, width: 494, height: 800)
        let right = Rect(x: 506, y: 0, width: 494, height: 800)

        let bounds = SplitHandleMetrics.bounds(
            left: left,
            right: right,
            orientation: .horizontal,
            gap: 12
        )

        #expect(bounds == Rect(x: 498, y: 376, width: 4, height: 48))
    }

    @Test("a zero-gap handle straddles both adjacent windows")
    func zeroGapHandleStraddlesBoundary() {
        let left = Rect(x: 0, y: 0, width: 500, height: 800)
        let right = Rect(x: 500, y: 0, width: 500, height: 800)

        let bounds = SplitHandleMetrics.bounds(
            left: left,
            right: right,
            orientation: .horizontal,
            gap: 0
        )

        #expect(bounds == Rect(x: 498, y: 376, width: 4, height: 48))
    }

    @Test("a vertical handle uses the horizontal pill and the same caps")
    func verticalHandleUsesBoundaryLength() {
        let top = Rect(x: 0, y: 0, width: 100, height: 400)
        let bottom = Rect(x: 0, y: 412, width: 100, height: 400)

        let bounds = SplitHandleMetrics.bounds(
            left: top,
            right: bottom,
            orientation: .vertical,
            gap: 12
        )

        #expect(bounds == Rect(x: 30, y: 404, width: 40, height: 4))
    }

    @Test("idle, hover and drag alpha are always visible with a clear hover state")
    func appearanceKeepsHandleVisible() {
        #expect(SplitHandleMetrics.alpha(isHovered: false, isDragging: false) == 0.45)
        #expect(SplitHandleMetrics.alpha(isHovered: true, isDragging: false) == 1.0)
        #expect(SplitHandleMetrics.alpha(isHovered: false, isDragging: true) == 1.0)
    }

    @Test("drag deltas come from screen movement rather than a moving handle's local frame")
    func dragDeltaUsesScreenCoordinates() {
        #expect(SplitHandleMetrics.ratioDelta(
            from: NSPoint(x: 100, y: 200),
            to: NSPoint(x: 105, y: 200),
            orientation: .horizontal
        ) == 0.005)
        #expect(SplitHandleMetrics.ratioDelta(
            from: NSPoint(x: 100, y: 200),
            to: NSPoint(x: 100, y: 208),
            orientation: .vertical
        ) == -0.01)
    }
}
