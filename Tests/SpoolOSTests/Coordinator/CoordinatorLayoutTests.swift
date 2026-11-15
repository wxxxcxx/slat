import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// One coordinator pass over an injected desktop world.
///
/// These scenarios replace the former shallow `LayoutApplier`, `ManagedWindows`, and layer-order unit
/// suites. Each test enters through a public coordinator operation and observes the resulting desktop
/// frame, writer sequence, or diagnostic event. Later Space, Manual Reconcile, and gesture tickets can use
/// `CoordinatorScenario` without rebuilding this wiring.
@Suite("Coordinator layout")
struct CoordinatorLayoutTests {

    @Suite("Placement and convergence")
    @MainActor
    struct PlacementAndConvergence {

        @Test("a fitting window is written to the container through the injected desktop")
        func fittingWindowIsPlacedAtContainerRect() {
            let id: WindowID = 6_000_001
            let scenario = CoordinatorScenario(
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 500, y: 400, width: 640, height: 480),
                        title: "Fits"
                    ),
                ],
                treeWindowIDs: [id]
            )

            scenario.layout()

            #expect(scenario.desktop.liveWindowBatchRequests.contains([id]))
            #expect(scenario.log.writes == [
                .init(kind: .place, windowID: id, frame: Rect(x: 12, y: 12, width: 976, height: 776))
            ])
            #expect(scenario.windowFrame(id) == Rect(x: 12, y: 12, width: 976, height: 776))
        }

        @Test("unknown constraints use the current frame and retry once limits arrive")
        func unknownConstraintsRetryAndPromote() {
            let first: WindowID = 6_000_080
            let second: WindowID = 6_000_081
            let unknown = WindowLimits()
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(
                        first,
                        frame: Rect(x: 100, y: 100, width: 600, height: 400),
                        title: "Late Limits 1",
                        limits: unknown
                    ),
                    SharedFixtures.window(
                        second,
                        frame: Rect(x: 750, y: 100, width: 600, height: 400),
                        title: "Late Limits 2",
                        limits: unknown
                    ),
                ],
                treeWindowIDs: [first, second]
            )

            scenario.layout()
            #expect(scenario.coordinator.needsConstraintRetry)
            #expect(!(scenario.windowFrame(first)?.intersects(scenario.screen) ?? false) ||
                    scenario.windowFrame(first)?.width == 600)

            let known = WindowLimits(
                minWidth: .finite(100),
                minHeight: .finite(82),
                maxWidth: .unbounded,
                maxHeight: .unbounded
            )
            scenario.desktop.setLimits(known, for: first)
            scenario.desktop.setLimits(known, for: second)
            scenario.scheduler.flushIfNeeded()

            #expect(!scenario.coordinator.needsConstraintRetry)
            let firstFrame = scenario.windowFrame(first)
            let secondFrame = scenario.windowFrame(second)
            #expect(firstFrame?.width == 482)
            #expect(secondFrame?.width == 482)
            #expect(firstFrame?.height == 776)
            #expect(secondFrame?.height == 776)
        }

        @Test("persistent unknown constraints stop after the bounded retry budget")
        func unknownConstraintRetriesAreBounded() {
            let id: WindowID = 6_000_082
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 100, y: 100, width: 600, height: 400),
                        title: "Unknown Forever",
                        limits: WindowLimits()
                    ),
                ],
                treeWindowIDs: [id]
            )

            for _ in 0..<6 {
                scenario.layout()
            }

            #expect(!scenario.coordinator.needsConstraintRetry)
        }

        @Test("an externally moved window is pulled back on the next pass")
        func externallyMovedWindowIsPulledBack() {
            let id: WindowID = 6_000_002
            let scenario = CoordinatorScenario(
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 500, y: 400, width: 640, height: 480),
                        title: "Moved"
                    ),
                ],
                treeWindowIDs: [id]
            )

            scenario.layout()
            scenario.moveExternally(id, to: Rect(x: 420, y: 300, width: 976, height: 776))
            scenario.layout()

            let expected = Rect(x: 12, y: 12, width: 976, height: 776)
            #expect(scenario.log.writes.count == 2)
            #expect(scenario.log.writes.last?.frame == expected)
            #expect(scenario.windowFrame(id) == expected)
        }

        @Test("a clamp within the write tolerance is accepted without another write")
        func clampedWidthWithinToleranceConverges() {
            let id: WindowID = 6_000_003
            let scenario = CoordinatorScenario(
                screen: Rect(x: 0, y: 0, width: 952, height: 518),
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 12, y: 12, width: 928, height: 494),
                        title: "Clamped"
                    ),
                ],
                treeWindowIDs: [id]
            )

            scenario.layout()
            scenario.setFrame(Rect(x: 12, y: 12, width: 930, height: 494), for: id)
            scenario.layout()

            #expect(scenario.log.writes.count == 1)
            #expect(scenario.windowFrame(id) == Rect(x: 12, y: 12, width: 930, height: 494))
        }

        @Test(
            "an unconfirmed frame stops after the retry limit with one cause-specific error",
            arguments: [
                UnconfirmedFrameFailure.clamped,
                UnconfirmedFrameFailure.unreadable,
            ]
        )
        func unconfirmedFrameGivesUp(failure: UnconfirmedFrameFailure) {
            let id: WindowID = failure == .clamped ? 6_000_004 : 6_000_005
            let screen = failure == .clamped
                ? Rect(x: 0, y: 0, width: 951, height: 518)
                : SharedFixtures.screen
            let container = failure == .clamped
                ? Rect(x: 12, y: 12, width: 927, height: 494)
                : Rect(x: 12, y: 12, width: 976, height: 776)
            let scenario = CoordinatorScenario(
                screen: screen,
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(id, frame: container, title: failure.rawValue),
                ],
                treeWindowIDs: [id]
            )

            switch failure {
            case .clamped:
                scenario.desktop.clampFrame(
                    id,
                    to: Rect(x: 12, y: 12, width: 930, height: 494)
                )
            case .unreadable:
                scenario.desktop.makeFrameUnreadable(id)
            }

            for _ in 0..<4 {
                scenario.layout()
            }

            let errors = scenario.log.diagnostics.filter { $0.level == .error }
            #expect(scenario.log.writes.count == ManagedWindows.unconfirmedRetryLimit)
            #expect(errors.count == 1)
            #expect(errors.first?.fields[DiagnosticField.window] == "\(id.rawValue)")
            #expect(errors.first?.message.contains(failure.expectedMessage) == true)
            #expect(scenario.log.diagnostics.filter { $0.level == .fault }.isEmpty)
        }

        @Test("a fixed-size window keeps its fixed width inside an overhanging centred frame")
        func fixedSizeWindowKeepsItsWidth() {
            let id: WindowID = 6_000_006
            let limits = WindowLimits(
                minWidth: 930,
                minHeight: 200,
                maxWidth: 930,
                maxHeight: nil
            )
            let scenario = CoordinatorScenario(
                screen: Rect(x: 0, y: 0, width: 952, height: 518),
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 12, y: 12, width: 928, height: 494),
                        title: "Fixed",
                        limits: limits
                    ),
                ],
                treeWindowIDs: [id]
            )

            scenario.layout()

            let expected = Rect(x: 11, y: 12, width: 930, height: 494)
            #expect(scenario.log.writes.last?.frame == expected)
            #expect(scenario.windowFrame(id) == expected)
        }
    }

    @Suite("Skipped work")
    @MainActor
    struct SkippedWork {

        @Test("split drag previews without writes and lands once on mouse-up")
        func splitDragPreviewsThenLandsOnce() throws {
            let first: WindowID = 6_001_100
            let second: WindowID = 6_001_101
            let scenario = CoordinatorScenario(
                config: LayoutConfig(padding: LayoutPadding(all: 0), gap: 12),
                windows: [
                    SharedFixtures.window(first, frame: Rect(x: 0, y: 0, width: 494, height: 800), title: "A"),
                    SharedFixtures.window(second, frame: Rect(x: 506, y: 0, width: 494, height: 800), title: "B"),
                ],
                treeWindowIDs: [first, second]
            )
            scenario.layout()
            let writesBeforeDrag = scenario.log.writes.count
            let root = try #require(scenario.tree.root)
            let layouts = scenario.tree.computeLayout(in: scenario.screen)
            let splitID = root.id
            let parentRect = try #require(layouts[splitID])

            scenario.tree.adjustRatio(
                splitNodeID: splitID,
                leftIndex: 0,
                delta: 0.1,
                minSize: scenario.config.minContainerSize,
                parentRect: parentRect
            )
            let spaceID = try #require(scenario.display.currentSpace)
            scenario.coordinator.updateSplitHandlePreview(spaceID: spaceID)
            scenario.tree.adjustRatio(
                splitNodeID: splitID,
                leftIndex: 0,
                delta: 0.05,
                minSize: scenario.config.minContainerSize,
                parentRect: parentRect
            )
            scenario.coordinator.updateSplitHandlePreview(spaceID: spaceID)

            #expect(scenario.log.writes.count == writesBeforeDrag)

            scenario.coordinator.finishSplitHandleDrag(spaceID: spaceID)

            let dragWrites = Array(scenario.log.writes.dropFirst(writesBeforeDrag))
            #expect(dragWrites.count == 2)
            #expect(dragWrites.allSatisfy { $0.kind == .interactivePlace })
        }

        @Test("interactive drag echoes do not schedule a full readback pass")
        func interactiveDragEchoesDoNotDirtyTheScheduler() throws {
            let first: WindowID = 6_001_102
            let second: WindowID = 6_001_103
            let session = TestSessionObserver()
            let scenario = CoordinatorScenario(
                windows: [
                    SharedFixtures.window(first, frame: Rect(x: 12, y: 12, width: 482, height: 776), title: "A"),
                    SharedFixtures.window(second, frame: Rect(x: 506, y: 12, width: 482, height: 776), title: "B"),
                ],
                treeWindowIDs: [first, second],
                sessionWindowSetObserver: session
            )
            scenario.layout()
            let spaceID = try #require(scenario.display.currentSpace)
            let readsAfterLayout = scenario.log.reads.count

            scenario.coordinator.setSplitHandleDragging(spaceID: spaceID, isDragging: true)
            scenario.emitWindowFact(.resized(first))
            scenario.scheduler.flushIfNeeded()
            #expect(scenario.log.reads.count == readsAfterLayout)

            scenario.coordinator.setSplitHandleDragging(spaceID: spaceID, isDragging: false)
            scenario.emitWindowFact(.moved(second))
            session.deliver([.onScreenChanged(first, isOnScreen: false)])
            scenario.scheduler.flushIfNeeded()
            #expect(scenario.log.reads.count == readsAfterLayout)
        }

        @Test("interactive drag parks a newly constrained window through the settled path")
        func interactiveDragUsesSettledParking() throws {
            let first: WindowID = 6_001_104
            let second: WindowID = 6_001_105
            let chromeLikeLimits = WindowLimits(
                minWidth: .finite(626),
                minHeight: .finite(469),
                maxWidth: .unbounded,
                maxHeight: .unbounded
            )
            let scenario = CoordinatorScenario(
                screen: Rect(x: 0, y: 0, width: 1_920, height: 1_080),
                config: LayoutConfig(padding: LayoutPadding(all: 0), gap: 12),
                windows: [
                    SharedFixtures.window(
                        first,
                        frame: Rect(x: 0, y: 0, width: 954, height: 1_080),
                        title: "A",
                        limits: chromeLikeLimits
                    ),
                    SharedFixtures.window(
                        second,
                        frame: Rect(x: 966, y: 0, width: 954, height: 1_080),
                        title: "B",
                        limits: chromeLikeLimits
                    ),
                ],
                treeWindowIDs: [first, second]
            )
            scenario.layout()
            let root = try #require(scenario.tree.root)
            let parentRect = try #require(scenario.tree.computeLayout(in: scenario.screen)[root.id])
            let before = scenario.log.writes.count

            scenario.tree.adjustRatio(
                splitNodeID: root.id,
                leftIndex: 0,
                delta: 0.4,
                minSize: scenario.config.minContainerSize,
                parentRect: parentRect
            )
            let spaceID = try #require(scenario.display.currentSpace)
            scenario.coordinator.finishSplitHandleDrag(spaceID: spaceID)

            let debugWrites = Array(scenario.log.writes.dropFirst(before))
            #expect(debugWrites.contains { $0.windowID == second && $0.kind == .park })

            let beforeRestore = scenario.log.writes.count
            scenario.tree.adjustRatio(
                splitNodeID: root.id,
                leftIndex: 0,
                delta: -0.4,
                minSize: scenario.config.minContainerSize,
                parentRect: parentRect
            )
            scenario.coordinator.finishSplitHandleDrag(spaceID: spaceID)

            let restoreWrites = Array(scenario.log.writes.dropFirst(beforeRestore))
            #expect(restoreWrites.contains { $0.windowID == second && $0.kind == .place })
            #expect(!restoreWrites.contains { $0.windowID == second && $0.kind == .interactivePlace })
        }

        @Test("an unchanged normal layout writes once and reports the skipped state")
        func unchangedNormalLayoutSkips() {
            let id: WindowID = 6_001_001
            let scenario = makeNormalScenario(id: id)

            scenario.layout()
            scenario.layout()

            let debug = scenario.log.diagnostics.filter { $0.level == .debug }
            #expect(scenario.log.writes.count == 1)
            #expect(debug.count == 1)
            #expect(debug.first?.fields[DiagnosticField.window] == "\(id.rawValue)")
            #expect(debug.first?.fields[DiagnosticField.reason] == "already in place")
            #expect(debug.first?.fields[DiagnosticField.state] == "normal")
        }

        @Test("disabling debug makes an otherwise unchanged skip silent")
        func disabledDebugMakesSkipSilent() {
            let id: WindowID = 6_001_002
            let scenario = makeNormalScenario(id: id)

            scenario.layout()
            scenario.diagnostics.enabledLevels.remove(.debug)
            scenario.layout()

            #expect(scenario.log.writes.count == 1)
            #expect(scenario.log.diagnostics.filter { $0.level == .debug }.isEmpty)
        }

        @Test("a visible window resized by its application is written back")
        func resizedVisibleWindowIsWrittenBack() {
            let id: WindowID = 6_001_003
            let scenario = makeNormalScenario(id: id)

            scenario.layout()
            scenario.setFrame(Rect(x: 12, y: 12, width: 640, height: 480), for: id)
            scenario.layout()

            let expected = Rect(x: 12, y: 12, width: 976, height: 776)
            #expect(scenario.log.writes.count == 2)
            #expect(scenario.windowFrame(id) == expected)
        }

        @Test("a parked proxy ignores capture resizing but is re-parked after the real window moves")
        func parkedProxySkipsCaptureResizeAndReparksAfterMovement() {
            let id: WindowID = 6_001_004
            let limits = WindowLimits(minWidth: 300, minHeight: 300)
            let scenario = CoordinatorScenario(
                screen: Rect(x: 0, y: 0, width: 200, height: 200),
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 500, y: 400, width: 640, height: 480),
                        title: "Parked",
                        limits: limits
                    ),
                ],
                treeWindowIDs: [id]
            )

            scenario.layout()
            guard let parked = scenario.windowFrame(id) else {
                Issue.record("the first layout must park the real window")
                return
            }
            #expect(scenario.log.writes.count == 1)
            #expect(scenario.standIns.presented[id] != nil)

            scenario.setFrame(
                Rect(x: parked.x, y: parked.y, width: parked.width + 300, height: parked.height + 200),
                for: id
            )
            scenario.layout()
            #expect(scenario.log.writes.count == 1, "capture-driven size changes at the parking origin are not layout drift")

            scenario.moveExternally(id, to: Rect(x: 500, y: 400, width: 640, height: 480))
            scenario.layout()
            #expect(scenario.log.writes.count == 2)
            #expect(scenario.windowFrame(id)?.origin == parked.origin)
        }

        private func makeNormalScenario(id: WindowID) -> CoordinatorScenario {
            CoordinatorScenario(
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 500, y: 400, width: 640, height: 480),
                        title: "Normal"
                    ),
                ],
                treeWindowIDs: [id]
            )
        }
    }

    @Suite("Diagnostics")
    @MainActor
    struct Diagnostics {

        @Test("a refused write is one error with a public reason and private title")
        func refusedWriteReportsErrorWithPrivateTitle() {
            let refusedID: WindowID = 6_002_001
            let placedID: WindowID = 6_002_002
            let title = "Untitled — secret document"
            let scenario = CoordinatorScenario(
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(
                        refusedID,
                        frame: Rect(x: 500, y: 400, width: 640, height: 480),
                        title: title
                    ),
                    SharedFixtures.window(
                        placedID,
                        frame: Rect(x: 500, y: 400, width: 640, height: 480),
                        title: "Still laid out"
                    ),
                ],
                treeWindowIDs: [refusedID, placedID]
            )
            scenario.rejectWrites(to: refusedID)

            scenario.layout()

            let errors = scenario.log.diagnostics.filter { $0.level == .error }
            #expect(errors.count == 1)
            #expect(errors.first?.fields[DiagnosticField.window] == "\(refusedID.rawValue)")
            #expect(errors.first?.fields[DiagnosticField.reason] != nil)
            #expect(errors.first?.privateFields[DiagnosticField.title] == title)
            #expect(errors.first?.fields[DiagnosticField.title] == nil)
            #expect(scenario.log.writes.count == 2, "one refusal must not stop the rest of the pass")
            #expect(scenario.windowFrame(placedID) == Rect(x: 506, y: 12, width: 482, height: 776))
        }

        @Test("a closed tree member is a fault and is removed from the layout")
        func closedTreeMemberReportsFault() {
            let id: WindowID = 6_002_003
            let scenario = CoordinatorScenario(
                config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 500, y: 400, width: 640, height: 480),
                        title: "Closing"
                    ),
                ],
                treeWindowIDs: [id]
            )
            scenario.close(id)

            #expect(scenario.reconcile() == .ran)

            let faults = scenario.log.diagnostics.filter { $0.level == .fault }
            #expect(faults.count == 1)
            #expect(faults.first?.message == "window in tree is no longer open")
            #expect(faults.first?.fields[DiagnosticField.window] == "\(id.rawValue)")
            #expect(scenario.log.diagnostics.filter { $0.level == .error }.isEmpty)
            #expect(scenario.tree.contains(windowID: id) == false)
        }

        @Test("a Space switch is one notice carrying the destination Space")
        func spaceSwitchReportsNotice() {
            let scenario = CoordinatorScenario()
            scenario.showSpace(SpaceID(2))

            scenario.coordinator.handleSpaceChanged()

            let notices = scenario.log.diagnostics.filter { $0.level == .notice }
            #expect(notices.count == 1)
            #expect(notices.first?.fields[DiagnosticField.space] == "2")
        }
    }

    @Suite("Layer selection")
    @MainActor
    struct LayerSelection {

        @Test("a non-tree top layer is skipped for the first tree member")
        func nonTreeTopLayerIsSkipped() {
            let order = dragAndDrop(windowOrder: [WindowID(900), WindowID(102), WindowID(101)])
            #expect(order == [WindowID(101), WindowID(103), WindowID(102)])
        }

        @Test("Spool surfaces, floats, and unrelated windows lose to a tree member")
        func nonMembersLoseToFirstTreeMember() {
            let order = dragAndDrop(
                windowOrder: [
                    WindowID(9_001),
                    WindowID(9_002),
                    WindowID(202),
                    WindowID(303),
                    WindowID(101),
                    WindowID(102),
                ],
                floating: [WindowID(202)]
            )
            #expect(order == [WindowID(103), WindowID(102), WindowID(101)])
        }

        @Test("multiple tree members follow their front-to-back layer order")
        func treeMembersFollowLayerOrder() {
            let order = dragAndDrop(windowOrder: [WindowID(303), WindowID(102), WindowID(101)])
            #expect(order == [WindowID(101), WindowID(103), WindowID(102)])
        }

        private func dragAndDrop(
            windowOrder: [WindowID],
            floating: [WindowID] = []
        ) -> [WindowID] {
            let scenario = CoordinatorScenario(treeWindowIDs: [101, 102, 103])
            scenario.desktop.setWindowOrder(windowOrder)
            for windowID in floating {
                scenario.coordinator.floatingLayer.add(windowID)
            }

            let target = scenario.tree.allLeaves().first { $0.windowID == WindowID(103) }!
            let targetRect = scenario.tree.computeLayout(in: scenario.screen)[target.node.id]!
            scenario.desktop.setPointerLocation(Point(x: 10, y: 10))
            scenario.events.onGesture?(.mouseDown(modifiers: [.option]))
            scenario.desktop.setPointerLocation(Point(x: targetRect.midX, y: targetRect.midY))
            scenario.events.onGesture?(.mouseUp)

            return scenario.tree.allLeaves().map(\.windowID)
        }
    }
}

enum UnconfirmedFrameFailure: String, CaseIterable, Sendable {
    case clamped
    case unreadable

    var expectedMessage: String {
        switch self {
        case .clamped:
            "not as requested"
        case .unreadable:
            "unreadable"
        }
    }
}
