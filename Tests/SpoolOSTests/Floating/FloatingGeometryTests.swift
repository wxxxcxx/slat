import Testing
import Foundation
import SpoolOS
@testable import SpoolCore

@Suite("FloatingGeometry command results")
struct FloatingGeometryTests {

    private let start = Rect(x: 100, y: 100, width: 400, height: 300)

    @Test("move requests use the pinned step and accumulate from the observed rectangle")
    func moveTargetsAccumulateByPinnedStep() {
        #expect(FloatingGeometry.moveStep == 20)
        #expect(FloatingGeometry.resizeStep == 20)

        let expected: [(Direction, Rect)] = [
            (.left, Rect(x: 80, y: 100, width: 400, height: 300)),
            (.right, Rect(x: 120, y: 100, width: 400, height: 300)),
            (.up, Rect(x: 100, y: 80, width: 400, height: 300)),
            (.down, Rect(x: 100, y: 120, width: 400, height: 300)),
        ]
        for (direction, result) in expected {
            #expect(FloatingGeometry.moveTarget(from: start, direction: direction) == result)
        }

        var current = Rect(x: 0, y: 0, width: 300, height: 300)
        for _ in 0..<3 {
            current = FloatingGeometry.moveTarget(from: current, direction: .right)
        }
        #expect(current.origin.x == 3 * FloatingGeometry.moveStep)
    }

    @Test("resize requests move the touched edge while anchoring the opposite edge")
    func resizeTargetsAnchorOppositeEdges() {
        let expected: [(Direction, Rect)] = [
            (.right, Rect(x: 100, y: 100, width: 420, height: 300)),
            (.left, Rect(x: 120, y: 100, width: 380, height: 300)),
            (.down, Rect(x: 100, y: 100, width: 400, height: 320)),
            (.up, Rect(x: 100, y: 120, width: 400, height: 280)),
        ]
        for (direction, result) in expected {
            #expect(FloatingGeometry.resizeTarget(from: start, direction: direction) == result)
        }
    }

    @Test("an exact hit is applied and an unchanged read-back is refused")
    func exactAndRefusedOutcomes() {
        let before = Rect(x: 10, y: 10, width: 200, height: 200)
        let requested = Rect(x: 30, y: 10, width: 200, height: 200)

        #expect(FloatingGeometry.outcome(
            before: before,
            requested: requested,
            observed: requested
        ) == .applied)

        #expect(FloatingGeometry.outcome(
            before: before,
            requested: requested,
            observed: before
        ) == .refused)
    }

    @Test("a partial change is clamped and reports the geometry to build on")
    func partialChangesAreClamped() {
        let before = Rect(x: 0, y: 0, width: 900, height: 922)

        #expect(FloatingGeometry.outcome(
            before: before,
            requested: Rect(x: 0, y: 0, width: 5000, height: 5000),
            observed: Rect(x: 0, y: 0, width: 5000, height: 922)
        ) == .clamped(actual: Rect(x: 0, y: 0, width: 5000, height: 922)))

        #expect(FloatingGeometry.outcome(
            before: before,
            requested: Rect(x: 0, y: 0, width: 980, height: 1002),
            observed: Rect(x: 0, y: 0, width: 980, height: 922)
        ) == .clamped(actual: Rect(x: 0, y: 0, width: 980, height: 922)))
    }

    @Test("geometry comparison treats only sub-pixel movement as noise")
    func comparisonUsesSubPixelTolerance() {
        let original = Rect(x: 10, y: 10, width: 100, height: 100)
        #expect(FloatingGeometry.rectsEqual(
            original,
            Rect(x: 10.4, y: 10.4, width: 100.4, height: 100.4)
        ))
        #expect(!FloatingGeometry.rectsEqual(
            original,
            Rect(x: 11, y: 10, width: 100, height: 100)
        ))
    }

    @Test("the settle window covers the measured platform latency")
    func settleWindowCoversReadBackLatency() {
        #expect(FloatingGeometry.settleTimeout >= 0.1)
        #expect(FloatingGeometry.settlePollInterval < FloatingGeometry.settleTimeout)
    }
}
