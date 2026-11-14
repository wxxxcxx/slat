import Testing
import SpoolOS
@testable import SpoolCore

@Suite("OverlayPlacement redraw decisions")
struct OverlayPlacementTests {

    private let current = Rect(x: 6, y: 6, width: 948, height: 588)

    @Test("an unplaced or hidden overlay is always placed")
    func firstOrHiddenPlacementRuns() {
        #expect(OverlayPlacement.needsPlacing(
            current: nil,
            isVisible: true,
            next: current
        ))
        #expect(OverlayPlacement.needsPlacing(
            current: current,
            isVisible: false,
            next: current
        ))
    }

    @Test("a visible overlay at its requested rectangle is not redrawn")
    func unchangedVisiblePlacementSkips() {
        #expect(!OverlayPlacement.needsPlacing(
            current: current,
            isVisible: true,
            next: current
        ))
    }

    @Test("a visible overlay is placed for any real rectangle change")
    func changedVisiblePlacementRuns() {
        let resized = Rect(x: 26, y: 6, width: 928, height: 588)
        let nudged = Rect(
            x: current.x + 1,
            y: current.y,
            width: current.width,
            height: current.height
        )

        #expect(OverlayPlacement.needsPlacing(
            current: current,
            isVisible: true,
            next: resized
        ))
        #expect(OverlayPlacement.needsPlacing(
            current: current,
            isVisible: true,
            next: nudged
        ))
    }
}
