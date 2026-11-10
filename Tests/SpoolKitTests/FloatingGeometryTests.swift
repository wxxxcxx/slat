import Testing
import Foundation
import SpoolKit
@testable import SpoolCore

/// Geometry tests. Every expectation traces to §4 of
/// `.scratch/floating-layer/spec.md`; the case is named per rule.
@Suite("Floating geometry")
struct FloatingGeometryTests {

    private func rect(_ originX: Double, _ originY: Double, _ width: Double, _ height: Double) -> Rect {
        Rect(x: originX, y: originY, width: width, height: height)
    }

    // MARK: - Move targets (§9.4 一次性增量语义)

    @Test("move shifts only the axis of the direction, by the fixed step")
    func moveTargets() {
        let start = rect(100, 100, 400, 300)

        let left = FloatingGeometry.moveTarget(from: start, direction: .left)
        #expect(left.origin.x == 100 - FloatingGeometry.moveStep)
        #expect(left.origin.y == 100)
        #expect(left.size == start.size)

        let right = FloatingGeometry.moveTarget(from: start, direction: .right)
        #expect(right.origin.x == 100 + FloatingGeometry.moveStep)
        #expect(right.origin.y == 100)

        let up = FloatingGeometry.moveTarget(from: start, direction: .up)
        #expect(up.origin.y == 100 - FloatingGeometry.moveStep)
        #expect(up.origin.x == 100)

        let down = FloatingGeometry.moveTarget(from: start, direction: .down)
        #expect(down.origin.y == 100 + FloatingGeometry.moveStep)
        #expect(down.origin.x == 100)
    }

    @Test("the step is 20 px, not a tunable guess")
    func stepIsPinned() {
        #expect(FloatingGeometry.moveStep == 20)
        #expect(FloatingGeometry.resizeStep == 20)
    }

    @Test("repeated moves accumulate from the observed current value")
    func movesAccumulate() {
        // "Press once, move once": three presses move 3x the step, provided each
        // press reads the geometry it produced rather than a cached original.
        var current = rect(0, 0, 300, 300)
        for _ in 0..<3 {
            current = FloatingGeometry.moveTarget(from: current, direction: .right)
        }
        #expect(current.origin.x == 3 * FloatingGeometry.moveStep)
    }

    // MARK: - Resize targets (§9.4)

    @Test("resize to the right and down pushes the far edge out")
    func resizeGrow() {
        let start = rect(100, 100, 400, 300)

        let wider = FloatingGeometry.resizeTarget(from: start, direction: .right)
        #expect(wider.size.width == 400 + FloatingGeometry.resizeStep)
        #expect(wider.origin.x == 100, "growing right must not move the left edge")

        let taller = FloatingGeometry.resizeTarget(from: start, direction: .down)
        #expect(taller.size.height == 300 + FloatingGeometry.resizeStep)
        #expect(taller.origin.y == 100, "growing down must not move the top edge")
    }

    @Test("resize to the left and up moves the origin so the far edge stays put")
    func resizeShrink() {
        let start = rect(100, 100, 400, 300)

        let narrower = FloatingGeometry.resizeTarget(from: start, direction: .left)
        #expect(narrower.size.width == 400 - FloatingGeometry.resizeStep)
        #expect(narrower.origin.x == 100 + FloatingGeometry.resizeStep)
        #expect(narrower.maxX == start.maxX, "the right edge must not move")

        let shorter = FloatingGeometry.resizeTarget(from: start, direction: .up)
        #expect(shorter.size.height == 300 - FloatingGeometry.resizeStep)
        #expect(shorter.origin.y == 100 + FloatingGeometry.resizeStep)
        #expect(shorter.maxY == start.maxY, "the bottom edge must not move")
    }

    // MARK: - Outcome judgement (§9.4 三层判定)

    @Test("an exact hit is applied")
    func applied() {
        let before = rect(10, 10, 200, 200)
        let requested = rect(30, 10, 200, 200)
        let outcome = FloatingGeometry.outcome(before: before, requested: requested, observed: requested)
        #expect(outcome == .applied)
    }

    @Test("unchanged geometry is a refusal, not a clamp")
    func refused() {
        // This is the Finder case measured on this machine: rc == 0, geometry
        // identical to before after a full second of polling.
        let before = rect(0, 0, 1470, 956)
        let requested = rect(0, 0, 1410, 896)
        let outcome = FloatingGeometry.outcome(before: before, requested: requested, observed: before)
        #expect(outcome == .refused)
    }

    @Test("a partial change is a clamp that reports the value to build on")
    func clamped() {
        // Measured on DBX: asking for (800, 2000) from (900, 922) left the width
        // at 900 and clamped the height to 922, while the API returned success.
        let before = rect(0, 0, 900, 922)
        let requested = rect(0, 0, 800, 2000)
        let observed = rect(0, 0, 900, 922)
        let outcome = FloatingGeometry.outcome(before: before, requested: requested, observed: observed)
        #expect(outcome == .refused, "no axis moved, so this is a refusal")

        // Asking for (5000, 5000) did widen to 5000 and clamp the height.
        let widthOnly = FloatingGeometry.outcome(
            before: before,
            requested: rect(0, 0, 5000, 5000),
            observed: rect(0, 0, 5000, 922)
        )
        #expect(widthOnly == .clamped(actual: rect(0, 0, 5000, 922)))
    }

    @Test("one axis applied and the other clamped is still a clamp")
    func singleAxisClamp() {
        let outcome = FloatingGeometry.outcome(
            before: rect(0, 0, 900, 922),
            requested: rect(0, 0, 980, 1002),
            observed: rect(0, 0, 980, 922)
        )
        #expect(outcome == .clamped(actual: rect(0, 0, 980, 922)))
    }

    @Test("sub-pixel noise counts as equal")
    func tolerance() {
        #expect(FloatingGeometry.rectsEqual(rect(10, 10, 100, 100), rect(10.4, 10.4, 100.4, 100.4)))
        #expect(!FloatingGeometry.rectsEqual(rect(10, 10, 100, 100), rect(12, 10, 100, 100)))
    }

    @Test("the settle window is long enough for the measured latency")
    func settleWindow() {
        // Measured settle time is 50–55ms; a single immediate read would misfire.
        #expect(FloatingGeometry.settleTimeout >= 0.1)
        #expect(FloatingGeometry.settlePollInterval < FloatingGeometry.settleTimeout)
    }
}
