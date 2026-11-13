import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// Recovery is one coordinator-level contract: geometry facts from every display enter restore or
/// rescue, and the observable result is where each real window ended up plus the counts and diagnostics
/// returned to the caller. These scenarios share `CoordinatorScenario` with the layout suite so the
/// fake desktop, displays, writer, diagnostics, stand-ins, and coordinator wiring are built once.
@Suite("Coordinator restore and rescue")
struct CoordinatorRestoreTests {

    private enum Fixture {
        static let screen = SharedFixtures.screen
        static let restoreRect = SharedFixtures.restoreRect
        static let rescueRect = Rect(x: 200, y: 200, width: 600, height: 400)
        static let secondDisplay = Rect(x: 1000, y: 0, width: 1000, height: 800)
        static let offEveryDisplay = Rect(x: 2500, y: 100, width: 700, height: 500)

        static func displays() -> [DisplayInfo] {
            [
                SharedFixtures.display(id: "main"),
                SharedFixtures.display(id: "second", secondDisplay, active: false),
            ]
        }

        static func placeWrites(
            _ log: OrderedEventLog,
            for windowID: WindowID,
            since baseline: Int = 0
        ) -> [OrderedEventLog.WriteEvent] {
            Array(log.writes.dropFirst(baseline)).filter {
                $0.windowID == windowID && $0.kind == .place
            }
        }
    }

    private enum RestoreFailure: CaseIterable, Sendable {
        case refused
        case originDropped
        case frameUnreadable

        var expectedMessage: String {
            switch self {
            case .refused:
                "window write refused"
            case .originDropped, .frameUnreadable:
                "window did not come back on screen"
            }
        }

        @MainActor
        func inject(into scenario: CoordinatorScenario, windowID: WindowID) {
            switch self {
            case .refused:
                scenario.writer.reject(windowID)
            case .originDropped:
                scenario.writer.ignoreOrigin(windowID)
            case .frameUnreadable:
                scenario.desktop.makeFrameUnreadable(windowID)
            }
        }
    }

    @Suite("Restore results")
    struct RestoreResults {

        @Test("restore moves only managed windows that are outside every display")
        @MainActor
        func restoreUsesAllDisplaysAndManagedMembership() {
            let onMain: WindowID = 11_000_001
            let onSecond: WindowID = 11_000_002
            let offEverywhere: WindowID = 11_000_003
            let stranger: WindowID = 11_000_004
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(onMain, frame: Rect(x: 100, y: 100, width: 500, height: 400), title: "Main"),
                    SharedFixtures.window(onSecond, frame: Rect(x: 100, y: 100, width: 500, height: 400), title: "Second"),
                    SharedFixtures.window(offEverywhere, frame: Rect(x: 100, y: 100, width: 500, height: 400), title: "Off every display"),
                ],
                treeWindowIDs: [onMain, onSecond, offEverywhere]
            )
            scenario.setDisplays(Fixture.displays())
            #expect(scenario.reconcile() == .ran, "the three tree windows must first be managed")

            scenario.moveExternally(onSecond, to: Rect(x: 1100, y: 100, width: 700, height: 500))
            scenario.moveExternally(offEverywhere, to: Fixture.offEveryDisplay)
            let strangerWindow = SharedFixtures.window(
                stranger,
                frame: Fixture.offEveryDisplay,
                title: "Never managed"
            )
            scenario.desktop.insert(strangerWindow.live, limits: strangerWindow.limits)

            let writesBefore = scenario.log.writes.count
            let errorsBefore = scenario.log.diagnostics.filter { $0.level == .error }.count
            let unrestored = scenario.restore()

            #expect(unrestored == 0, "the managed window outside every display was restored")
            #expect(scenario.windowFrame(offEverywhere) == Fixture.restoreRect)
            #expect(scenario.windowFrame(onMain) != Fixture.restoreRect, "an on-screen window must stay in its tree slot")
            #expect(scenario.windowFrame(onSecond) == Rect(x: 1100, y: 100, width: 700, height: 500),
                    "a window on the second display is already visible")
            #expect(scenario.windowFrame(stranger) == Fixture.offEveryDisplay,
                    "a window Spool never managed is outside restore's scope")
            #expect(Fixture.placeWrites(scenario.log, for: onMain, since: writesBefore).isEmpty)
            #expect(Fixture.placeWrites(scenario.log, for: onSecond, since: writesBefore).isEmpty)
            #expect(Fixture.placeWrites(scenario.log, for: stranger, since: writesBefore).isEmpty)
            #expect(!Fixture.placeWrites(scenario.log, for: offEverywhere, since: writesBefore).isEmpty)
            #expect(scenario.log.diagnostics.filter { $0.level == .error }.count == errorsBefore)
        }

        @Test("restore accepts an application-clamped frame and restores Spool's own parked window")
        @MainActor
        func restoreAcceptsClampedLandingForOwnParkedWindow() throws {
            let roomy: WindowID = 11_000_011
            let parked: WindowID = 11_000_012
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(roomy, frame: Rect(x: 12, y: 12, width: 400, height: 300), title: "Roomy"),
                    SharedFixtures.window(
                        parked,
                        frame: Rect(x: 500, y: 12, width: 400, height: 500),
                        title: "Clamped on return",
                        limits: WindowLimits(minWidth: 100, minHeight: 900)
                    ),
                ],
                treeWindowIDs: [roomy, parked]
            )
            #expect(scenario.reconcile() == .ran)

            let parkedFrame = try #require(scenario.windowFrame(parked))
            #expect(parkedFrame.x >= Fixture.screen.maxX - 5, "layout must park the oversized window")
            #expect(scenario.log.standIns.contains { $0.windowID == parked && $0.kind == .present(.snapshot(nil)) },
                    "the parked window must have its stand-in, so restore includes it")

            scenario.desktop.clampFrame(
                parked,
                to: Rect(x: Fixture.restoreRect.x, y: Fixture.restoreRect.y, width: 700, height: 584)
            )
            let errorsBefore = scenario.log.diagnostics.filter { $0.level == .error }.count
            let unrestored = scenario.restore()

            #expect(unrestored == 0, "a frame fully inside a display is landed even when the application clamps its height")
            #expect(scenario.windowFrame(parked) == Rect(x: 150, y: 150, width: 700, height: 584))
            #expect(scenario.log.diagnostics.filter { $0.level == .error }.count == errorsBefore)
        }

        @Test("a failed restore reports one unrestored window and one error", arguments: RestoreFailure.allCases)
        @MainActor
        private func failedRestoreIsCountedAndReported(_ failure: RestoreFailure) {
            let id: WindowID = 11_000_021
            let scenario = CoordinatorScenario(
                windows: [SharedFixtures.window(id, frame: Rect(x: 100, y: 100, width: 640, height: 480), title: "Immovable")],
                treeWindowIDs: [id]
            )
            #expect(scenario.reconcile() == .ran)
            failure.inject(into: scenario, windowID: id)
            scenario.moveExternally(id, to: Rect(x: 2000, y: 0, width: 640, height: 480))

            let errorsBefore = scenario.log.diagnostics.filter { $0.level == .error }.count
            let unrestored = scenario.restore()

            #expect(unrestored == 1, "the window stayed offscreen and must be counted")
            let errors = scenario.log.diagnostics.dropFirst(errorsBefore).filter { $0.level == .error }
            #expect(errors.count == 1, "one failed window has one window-level diagnostic")
            #expect(errors.first?.fields[DiagnosticField.window] == "\(id.rawValue)")
            #expect(errors.first?.fields[DiagnosticField.reason] != nil)
            #expect(errors.first?.message == failure.expectedMessage)
        }

        @Test("restore verifies the landing and can retry an earlier partial write")
        @MainActor
        func restoreRetriesAfterOriginWasDropped() {
            let id: WindowID = 11_000_031
            let scenario = CoordinatorScenario(
                windows: [SharedFixtures.window(id, frame: Rect(x: 100, y: 100, width: 640, height: 480), title: "Retry")],
                treeWindowIDs: [id]
            )
            #expect(scenario.reconcile() == .ran)
            scenario.writer.ignoreOrigin(id)
            scenario.moveExternally(id, to: Rect(x: 1919, y: 819, width: 700, height: 500))

            #expect(scenario.restore() == 1, "a successful write that did not move the origin is not a restore")

            scenario.writer.honorOrigin(id)
            #expect(scenario.restore() == 0, "the next restore must verify the newly landed origin")
            #expect(scenario.windowFrame(id) == Fixture.restoreRect)
        }

        @Test("restore leaves hidden and unaddressable offscreen windows alone")
        @MainActor
        func restoreExcludesWindowsWithNoUsefulWrite() {
            let hidden: WindowID = 11_000_041
            let helper: WindowID = 11_000_042
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(hidden, frame: Rect(x: 100, y: 100, width: 640, height: 480), title: "Hidden"),
                    SharedFixtures.window(helper, frame: Rect(x: 100, y: 100, width: 312, height: 237), title: "Helper"),
                ],
                treeWindowIDs: [hidden, helper]
            )
            #expect(scenario.reconcile() == .ran)
            scenario.moveExternally(hidden, to: Rect(x: 2000, y: 100, width: 640, height: 480))
            scenario.moveExternally(helper, to: Rect(x: 1919, y: 1463, width: 312, height: 237))
            scenario.desktop.setHidden(true, for: hidden)
            scenario.desktop.makeUnaddressable(helper)

            let writesBefore = scenario.log.writes.count
            let errorsBefore = scenario.log.diagnostics.filter { $0.level == .error }.count
            let unrestored = scenario.restore()

            #expect(unrestored == 0, "neither window can be acted on by restore")
            #expect(Fixture.placeWrites(scenario.log, for: hidden, since: writesBefore).isEmpty)
            #expect(Fixture.placeWrites(scenario.log, for: helper, since: writesBefore).isEmpty)
            #expect(scenario.log.diagnostics.filter { $0.level == .error }.count == errorsBefore)
        }
    }

    @Suite("Rescue results")
    struct RescueResults {

        @Test("rescue leaves Spool's own parked window alone and rescues a genuine orphan")
        @MainActor
        func rescueProtectsOwnParkedWindow() {
            let roomy: WindowID = 11_000_101
            let parked: WindowID = 11_000_102
            let orphan: WindowID = 11_000_103
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(roomy, frame: Rect(x: 12, y: 12, width: 400, height: 300), title: "Roomy"),
                    SharedFixtures.window(
                        parked,
                        frame: Rect(x: 500, y: 12, width: 400, height: 500),
                        title: "Parked by Spool",
                        limits: WindowLimits(minWidth: 100, minHeight: 900)
                    ),
                ],
                treeWindowIDs: [roomy, parked]
            )
            #expect(scenario.reconcile() == .ran)
            let parkedFrame = scenario.windowFrame(parked)
            #expect(parkedFrame.map { $0.x >= Fixture.screen.maxX - 5 } == true)

            let orphanWindow = SharedFixtures.window(
                orphan,
                frame: Fixture.offEveryDisplay,
                title: "Previous run orphan"
            )
            scenario.desktop.insert(orphanWindow.live, limits: orphanWindow.limits)
            let writesBefore = scenario.log.writes.count
            let outcome = scenario.rescue()

            #expect(outcome.scanned == 3)
            #expect(outcome.offscreen == 1, "only the genuine orphan is a rescue candidate")
            #expect(outcome.moved == 1)
            #expect(outcome.refused == 0)
            #expect(scenario.windowFrame(parked) == parkedFrame, "rescue must not pull Spool's own parked window back")
            #expect(scenario.windowFrame(orphan) == Fixture.rescueRect)
            #expect(Fixture.placeWrites(scenario.log, for: parked, since: writesBefore)
                .allSatisfy { $0.frame != Fixture.rescueRect })
            #expect(!scenario.log.diagnostics.contains {
                $0.message == "window rescued from offscreen"
                    && $0.fields[DiagnosticField.window] == "\(parked.rawValue)"
            })
        }

        @Test("rescue counts offscreen, moved, refused, and unreadable windows across displays")
        @MainActor
        func rescueCountsEveryOutcome() {
            let movedOne: WindowID = 11_000_111
            let movedTwo: WindowID = 11_000_112
            let refused: WindowID = 11_000_113
            let unaddressable: WindowID = 11_000_114
            let onScreen: WindowID = 11_000_115
            let onSecond: WindowID = 11_000_116
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(movedOne, frame: Fixture.offEveryDisplay, title: "Moved one"),
                    SharedFixtures.window(movedTwo, frame: Fixture.offEveryDisplay, title: "Moved two"),
                    SharedFixtures.window(refused, frame: Fixture.offEveryDisplay, title: "Refused"),
                    SharedFixtures.window(unaddressable, frame: Fixture.offEveryDisplay, title: "Unaddressable"),
                    SharedFixtures.window(onScreen, frame: Rect(x: 100, y: 100, width: 600, height: 400), title: "In place"),
                    SharedFixtures.window(onSecond, frame: Rect(x: 1100, y: 100, width: 700, height: 500), title: "Second display"),
                ]
            )
            scenario.setDisplays(Fixture.displays())
            scenario.writer.reject(refused)
            scenario.desktop.makeUnaddressable(unaddressable)
            let writesBefore = scenario.log.writes.count

            let outcome = scenario.rescue()

            #expect(outcome.scanned == 6)
            #expect(outcome.readable == 5)
            #expect(outcome.unreadable == 1)
            #expect(outcome.offscreen == 3, "the second-display and in-place windows are not offscreen")
            #expect(outcome.moved == 2)
            #expect(outcome.refused == 1)
            #expect(scenario.windowFrame(movedOne) == Fixture.rescueRect)
            #expect(scenario.windowFrame(movedTwo) == Fixture.rescueRect)
            #expect(scenario.windowFrame(onScreen) == Rect(x: 100, y: 100, width: 600, height: 400))
            #expect(scenario.windowFrame(onSecond) == Rect(x: 1100, y: 100, width: 700, height: 500))
            #expect(Fixture.placeWrites(scenario.log, for: onScreen, since: writesBefore).isEmpty)
            #expect(Fixture.placeWrites(scenario.log, for: onSecond, since: writesBefore).isEmpty)
            #expect(Fixture.placeWrites(scenario.log, for: unaddressable, since: writesBefore).isEmpty)
        }

        @Test("the rescue summary preserves partial and unverifiable failure semantics")
        func rescueSummaryDistinguishesFailureShapes() {
            let clean = RescueSummary.describe(scanned: 2, offscreen: 2, moved: 2, unreadable: 0)
            #expect(clean.isFailure == false)

            let partial = RescueSummary.describe(scanned: 5, offscreen: 3, moved: 2, unreadable: 0)
            #expect(partial.isFailure)
            #expect(partial.message.contains("2 of 3"))
            #expect(partial.message.contains("1 refused"))

            let unreadable = RescueSummary.describe(scanned: 3, offscreen: 0, moved: 0, unreadable: 3)
            #expect(unreadable.isFailure)
            #expect(!unreadable.message.contains("Nothing to rescue"))

            let nothing = RescueSummary.describe(scanned: 2, offscreen: 0, moved: 0, unreadable: 0)
            #expect(nothing.isFailure == false)
            #expect(nothing.message.contains("Nothing to rescue"))
        }
    }

    @Suite("Floating ownership")
    struct FloatingOwnership {

        @Test("a float returns to the tree when its subrole becomes readable")
        @MainActor
        func unreadableSubroleBecomingReadableReturnsToTree() {
            let id: WindowID = 11_000_201
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 100, y: 100, width: 600, height: 400),
                        title: "Late subrole",
                        subrole: nil
                    ),
                ]
            )

            #expect(scenario.reconcile() == .ran)
            #expect(scenario.coordinator.floatingLayer.order == [id])
            #expect(scenario.tree.allWindowIDs.isEmpty)

            scenario.desktop.setSubrole("AXStandardWindow", for: id)
            #expect(scenario.reconcile() == .ran)
            #expect(scenario.tree.allWindowIDs == [id])
            #expect(scenario.coordinator.floatingLayer.order.isEmpty)
        }

        @Test("a window the user floated stays floating across reconciliation")
        @MainActor
        func userFloatedWindowStaysFloating() {
            let id: WindowID = 11_000_202
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 100, y: 100, width: 600, height: 400),
                        title: "User float"
                    ),
                ]
            )

            #expect(scenario.reconcile() == .ran)
            #expect(scenario.tree.allWindowIDs == [id])
            scenario.coordinator.focusTiling()
            #expect(scenario.coordinator.toggleFloating() == .floating)
            #expect(scenario.coordinator.floatingLayer.order == [id])

            _ = scenario.reconcile()
            #expect(scenario.coordinator.floatingLayer.order == [id],
                    "reconciliation must not overwrite the user's layer choice")
            #expect(scenario.tree.allWindowIDs.isEmpty)
        }
    }
}
