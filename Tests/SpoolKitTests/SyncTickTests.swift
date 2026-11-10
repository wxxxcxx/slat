import Testing
import Foundation
import SpoolKit
@testable import SpoolCore

/// Tests for "the 0.3s tick lays out even when no window joined or left the Space".
///
/// Tracing:
/// - `Sources/SpoolCore/Runtime/SyncTick.swift` — `steps(afterReconciling:)`, `run(afterReconciling:on:)`.
/// - `Sources/SpoolCore/TilingCoordinator.swift` — `syncWindows` delegates to `SyncTick.run`.
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — `needsApply`, which keeps the unconditional layout pass
///   free of writes for windows that did not move.
/// - Defect: a tiled window dragged by its title bar was never pulled back, because `syncWindows` skipped
///   `applyLayout()` whenever membership was unchanged.
///
/// The first group drives the step list through a recording runner. The last group reads the coordinator's
/// source, because its `syncWindows` is private and its first statements ask macOS which Space is active:
/// reaching it from a test would need a live desktop and several permissions. Reading the one call that
/// matters is the smallest guard available for that seam; the alternative is no guard at all.
@Suite("Sync tick lays out without a membership change")
struct SyncTickTests {

    // MARK: - Fixture

    /// Records the steps a tick performed, in order, instead of touching a desktop.
    @MainActor
    private final class RecordingRunner: SyncTickRunner {
        private(set) var calls: [String] = []
        private(set) var clickFlags: [Bool] = []

        func applyLayout() {
            calls.append("layout")
        }

        func checkAndUpdateFocus(fromClick: Bool) {
            calls.append("focusCheck")
            clickFlags.append(fromClick)
        }
    }

    // MARK: - The step list

    @Test("a changed-membership tick lays out and does not re-check focus")
    @MainActor
    func changedMembershipLaysOut() {
        #expect(SyncTick.steps(afterReconciling: true) == [.layout])

        let runner = RecordingRunner()
        SyncTick.run(afterReconciling: true, on: runner)
        #expect(runner.calls == ["layout"])
    }

    @Test("an unchanged-membership tick lays out first, then re-checks focus")
    @MainActor
    func unchangedMembershipStillLaysOut() {
        #expect(SyncTick.steps(afterReconciling: false) == [.layout, .focusCheck])

        let runner = RecordingRunner()
        SyncTick.run(afterReconciling: false, on: runner)
        #expect(runner.calls == ["layout", "focusCheck"])
    }

    /// The defect itself. Mutating `steps` to return `[.focusCheck]` or `[]` for the unchanged case makes this
    /// test and `unchangedMembershipStillLaysOut` fail.
    @Test("Regression: a tick with no membership change still performs the layout pass")
    @MainActor
    func regressionUnchangedMembershipKeepsLayout() {
        let runner = RecordingRunner()
        SyncTick.run(afterReconciling: false, on: runner)

        #expect(runner.calls.contains("layout"), "a tick without a membership change must still lay out")
        #expect(
            runner.calls.filter { $0 == "layout" }.count == 1,
            "the layout pass must run exactly once per tick, not once per window or per step"
        )
    }

    @Test("the focus re-check a tick runs is never the click path")
    @MainActor
    func focusCheckIsNotAClick() {
        let runner = RecordingRunner()
        SyncTick.run(afterReconciling: false, on: runner)

        #expect(runner.clickFlags == [false])
    }

    // MARK: - The two halves together

    @Test("a dragged tiled window is pulled back by the layout pass of an unchanged-membership tick")
    @MainActor
    func draggedWindowIsPulledBackByTheTick() {
        // What the last pass recorded for a visible (State 1) container.
        let containerFrame = Rect(x: 120, y: 80, width: 800, height: 600)
        let recorded = LayoutEffect.placeRealWindow(frame: containerFrame)
        // What Accessibility reports after the user dragged the title bar 300 points to the right.
        let draggedFrame = Rect(x: 420, y: 80, width: 800, height: 600)

        // The tick says the layout pass runs even though membership did not change.
        #expect(SyncTick.steps(afterReconciling: false).contains(.layout))

        // And that pass decides per window, asking Accessibility rather than trusting the record.
        #expect(
            LayoutApplier.needsApply(effect: recorded, lastApplied: recorded, liveFrame: draggedFrame),
            "the layout pass the tick now runs must find the dragged window and write its frame back"
        )
    }

    @Test("a window that did not move costs no write on the extra layout pass")
    @MainActor
    func unmovedWindowSkipsTheExtraPass() {
        // Running the pass every tick must not turn into a redraw every tick.
        let containerFrame = Rect(x: 120, y: 80, width: 800, height: 600)
        let recorded = LayoutEffect.placeRealWindow(frame: containerFrame)

        #expect(
            LayoutApplier.needsApply(effect: recorded, lastApplied: recorded, liveFrame: containerFrame) == false,
            "an unmoved tiled window must stay skipped, or the tick would write on every 0.3s pass"
        )
    }

    // MARK: - The call site

    /// Where `TilingCoordinator.swift` lives, derived from this file's own path: `<repo>/Tests/SpoolKitTests/`.
    private static var coordinatorSourcePath: String {
        var url = URL(filePath: #filePath)
        url.deleteLastPathComponent()   // SyncTickTests.swift
        url.deleteLastPathComponent()   // SpoolKitTests
        url.deleteLastPathComponent()   // Tests
        url.append(path: "Sources/SpoolCore/TilingCoordinator.swift")
        return url.path
    }

    /// `syncWindows` is private and starts by asking macOS which Space is active, so a test cannot call it.
    /// The one thing that must not change is that its body delegates the tick to `SyncTick` instead of
    /// deciding for itself: reverting to `if membershipChanged { applyLayout() } else { checkAndUpdateFocus() }`
    /// brings the defect back while every other test in this file still passes. This reads the source to keep
    /// that from happening silently.
    @Test("the coordinator's tick delegates to SyncTick rather than deciding for itself")
    func coordinatorTickDelegatesToSyncTick() throws {
        let source = try String(contentsOfFile: Self.coordinatorSourcePath, encoding: .utf8)
        let body = try #require(tickBody(in: source), "syncWindows must exist in TilingCoordinator.swift")

        #expect(body.contains("SyncTick.run(afterReconciling: membershipChanged, on: self)"))
        #expect(
            body.contains("applyLayout()") == false && body.contains("checkAndUpdateFocus()") == false,
            "the tick must not branch on membershipChanged itself: that is the branch SyncTick replaces"
        )
    }

    /// The source of `private func syncWindows() { … }`, brace-matched from its signature.
    private func tickBody(in source: String) -> String? {
        guard let signature = source.range(of: "private func syncWindows() {") else { return nil }

        var depth = 0
        var index = signature.lowerBound
        while index < source.endIndex {
            let character = source[index]
            if character == "{" {
                depth += 1
            } else if character == "}" {
                depth -= 1
                if depth == 0 {
                    return String(source[signature.upperBound..<index])
                }
            }
            index = source.index(after: index)
        }
        return nil
    }
}
