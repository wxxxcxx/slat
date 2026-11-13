import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 拖动与命中的协调器场景。
///
/// 命中判定在 `DragToSwap.containerUnder` 上单独验证；其余场景都从 `SystemEventSources` 或
/// `ProxyEventSource` 进入协调器，只观察树、桌面写入、事实读取与 `requestReconcile()` 的结果。
/// 真实窗口拖动与 stand-in 拖动使用同一套手势条件和命中判定，因此能在同一个参数化场景中验证。
@Suite("Coordinator drag gestures")
struct CoordinatorDragGestureTests {

    private static let cmdAlt: KeyModifiers = [.command, .option]
    private static let source = WindowID(101)
    private static let targetWindow = WindowID(102)
    private static let insideSource = Point(x: 250, y: 400)
    private static let insideTarget = Point(x: 750, y: 400)
    private static let gap = Point(x: 500, y: 400)

    enum DragSurface: String, CaseIterable, Sendable, CustomTestStringConvertible {
        case realWindow
        case standIn

        var testDescription: String {
            switch self {
            case .realWindow: "real window"
            case .standIn: "stand-in"
            }
        }
    }

    struct IncompleteModifierCase: Sendable, CustomTestStringConvertible {
        let surface: DragSurface
        let modifiers: KeyModifiers
        let description: String

        var testDescription: String { description }
    }

    @Suite("Hit testing")
    @MainActor
    struct HitTesting {

        @Test("a cursor inside a container returns that leaf and its current window")
        func cursorInsideContainerReturnsLeaf() {
            let scenario = CoordinatorDragGestureTests.makeScenario()
            let leaf = scenario.tree.allLeaves().first { $0.windowID == CoordinatorDragGestureTests.source }!
            let layouts = scenario.tree.computeLayout(in: scenario.geometry.visibleFrame)

            let hit = DragToSwap.containerUnder(
                cursor: CoordinatorDragGestureTests.insideSource,
                excluding: CoordinatorDragGestureTests.targetWindow,
                in: scenario.tree,
                geometry: scenario.geometry
            )

            #expect(hit?.leafID == leaf.node.id)
            #expect(hit?.windowID == CoordinatorDragGestureTests.source)
            #expect(hit?.rect == layouts[leaf.node.id])
        }

        @Test("the dragged window's own slot and empty padding are not drop targets")
        func ownSlotAndPaddingMiss() {
            let scenario = CoordinatorDragGestureTests.makeScenario(padding: 12)

            #expect(
                DragToSwap.containerUnder(
                    cursor: CoordinatorDragGestureTests.insideSource,
                    excluding: CoordinatorDragGestureTests.source,
                    in: scenario.tree,
                    geometry: scenario.geometry
                ) == nil,
                "dropping on the source's own slot is a no-op, not a swap"
            )
            #expect(
                DragToSwap.containerUnder(
                    cursor: Point(x: 5, y: 5),
                    excluding: CoordinatorDragGestureTests.source,
                    in: scenario.tree,
                    geometry: scenario.geometry
                ) == nil,
                "padding belongs to no leaf container"
            )
        }

        @Test("an unrelated window under the cursor cannot start a swap")
        func unrelatedWindowCannotStartSwap() {
            let scenario = CoordinatorDragGestureTests.makeScenario(extraWindows: [WindowID(999)])
            let originalOrder = scenario.tree.allLeaves().map(\.windowID)

            scenario.desktop.setPointerLocation(CoordinatorDragGestureTests.insideSource)
            scenario.desktop.setWindowOrder([WindowID(999)])
            scenario.events.onGesture?(.mouseDown(modifiers: CoordinatorDragGestureTests.cmdAlt))
            scenario.desktop.setPointerLocation(CoordinatorDragGestureTests.insideTarget)
            scenario.events.onGesture?(.mouseUp)
            scenario.scheduler.flushIfNeeded()

            #expect(
                scenario.tree.allLeaves().map(\.windowID) == originalOrder,
                "a window outside the tree has no source slot to swap"
            )
        }
    }

    @Suite("Modifier and drop results")
    @MainActor
    struct ModifierAndDropResults {

        @Test(
            "cmd+alt at mouse down swaps only when either drag surface is released over another container",
            arguments: DragSurface.allCases
        )
        func armedDropSwapsAtRelease(_ surface: DragSurface) {
            let scenario = CoordinatorDragGestureTests.makeScenario()
            let originalOrder = scenario.tree.allLeaves().map(\.windowID)
            let layouts = scenario.tree.computeLayout(in: scenario.screen)
            let sourceLeaf = scenario.tree.allLeaves().first { $0.windowID == CoordinatorDragGestureTests.source }!
            let targetLeaf = scenario.tree.allLeaves().first { $0.windowID == CoordinatorDragGestureTests.targetWindow }!
            let sourceFrame = layouts[sourceLeaf.node.id]!
            let targetFrame = layouts[targetLeaf.node.id]!

            CoordinatorDragGestureTests.press(
                surface,
                in: scenario,
                modifiers: CoordinatorDragGestureTests.cmdAlt,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.move(
                surface,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideTarget,
                source: CoordinatorDragGestureTests.source
            )

            #expect(
                scenario.tree.allLeaves().map(\.windowID) == originalOrder,
                "the tree changes only on release"
            )

            CoordinatorDragGestureTests.release(
                surface,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideTarget,
                source: CoordinatorDragGestureTests.source
            )
            scenario.scheduler.flushIfNeeded()

            #expect(scenario.tree.allLeaves().map(\.windowID) == [CoordinatorDragGestureTests.targetWindow,
                                                                  CoordinatorDragGestureTests.source])
            #expect(scenario.windowFrame(CoordinatorDragGestureTests.source) == targetFrame)
            #expect(scenario.windowFrame(CoordinatorDragGestureTests.targetWindow) == sourceFrame)
        }

        @Test("a drag with absent or incomplete modifiers never swaps", arguments: incompleteModifierCases)
        func incompleteModifiersNeverSwap(_ testCase: IncompleteModifierCase) {
            let scenario = CoordinatorDragGestureTests.makeScenario()
            let originalOrder = scenario.tree.allLeaves().map(\.windowID)

            CoordinatorDragGestureTests.press(
                testCase.surface,
                in: scenario,
                modifiers: testCase.modifiers,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.move(
                testCase.surface,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideTarget,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.release(
                testCase.surface,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideTarget,
                source: CoordinatorDragGestureTests.source
            )
            scenario.scheduler.flushIfNeeded()

            #expect(scenario.tree.allLeaves().map(\.windowID) == originalOrder)
        }

        @Test("an armed miss leaves the tree and dirty state alone", arguments: DragSurface.allCases)
        func armedMissLeavesNoWork(_ surface: DragSurface) {
            let scenario = CoordinatorDragGestureTests.makeScenario()
            let originalOrder = scenario.tree.allLeaves().map(\.windowID)

            CoordinatorDragGestureTests.press(
                surface,
                in: scenario,
                modifiers: CoordinatorDragGestureTests.cmdAlt,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.move(
                surface,
                in: scenario,
                cursor: CoordinatorDragGestureTests.gap,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.release(
                surface,
                in: scenario,
                cursor: CoordinatorDragGestureTests.gap,
                source: CoordinatorDragGestureTests.source
            )
            let readsAfterRelease = scenario.log.reads.count
            scenario.scheduler.flushIfNeeded()

            #expect(scenario.tree.allLeaves().map(\.windowID) == originalOrder)
            #expect(
                scenario.log.reads.count == readsAfterRelease,
                "a miss has no tree change to reconcile"
            )
        }

        @Test("armed state does not leak from a stand-in drop into the next real drag")
        func armedStateDoesNotLeakAcrossDragSurfaces() {
            let scenario = CoordinatorDragGestureTests.makeScenario()

            CoordinatorDragGestureTests.press(
                .standIn,
                in: scenario,
                modifiers: CoordinatorDragGestureTests.cmdAlt,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.move(
                .standIn,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideTarget,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.release(
                .standIn,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideTarget,
                source: CoordinatorDragGestureTests.source
            )
            #expect(
                scenario.tree.allLeaves().map(\.windowID) == [CoordinatorDragGestureTests.targetWindow,
                                                              CoordinatorDragGestureTests.source]
            )

            CoordinatorDragGestureTests.press(
                .realWindow,
                in: scenario,
                modifiers: [],
                source: CoordinatorDragGestureTests.source,
                at: CoordinatorDragGestureTests.insideTarget
            )
            CoordinatorDragGestureTests.move(
                .realWindow,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideSource,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.release(
                .realWindow,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideSource,
                source: CoordinatorDragGestureTests.source
            )

            #expect(
                scenario.tree.allLeaves().map(\.windowID) == [CoordinatorDragGestureTests.targetWindow,
                                                              CoordinatorDragGestureTests.source],
                "the previous stand-in gesture must not arm this real drag"
            )
        }
    }

    @Suite("Gate and dirty state")
    @MainActor
    struct GateAndDirtyState {

        @Test("mouse down and mouse up by themselves neither dirty nor lay out")
        func mouseEdgesDoNotDirtyOrLayout() {
            let scenario = CoordinatorDragGestureTests.makeScenario()
            scenario.scheduler.flushIfNeeded()
            let originalOrder = scenario.tree.allLeaves().map(\.windowID)

            scenario.desktop.setPointerLocation(CoordinatorDragGestureTests.insideSource)
            scenario.desktop.setWindowOrder([CoordinatorDragGestureTests.source])
            scenario.events.onGesture?(.mouseDown(modifiers: []))
            scenario.events.onGesture?(.mouseUp)

            let readsAfterMouseUp = scenario.log.reads.count
            let writesAfterMouseUp = scenario.log.writes.count
            scenario.scheduler.flushIfNeeded()

            #expect(scenario.tree.allLeaves().map(\.windowID) == originalOrder)
            #expect(scenario.log.reads.count == readsAfterMouseUp)
            #expect(scenario.log.writes.count == writesAfterMouseUp)
        }

        @Test("an armed real drag keeps the tree still, then lays out after the release swap")
        func armedRealDragSwapsOnlyAtRelease() {
            let scenario = CoordinatorDragGestureTests.makeScenario()
            let originalOrder = scenario.tree.allLeaves().map(\.windowID)
            let layouts = scenario.tree.computeLayout(in: scenario.screen)
            let sourceLeaf = scenario.tree.allLeaves().first { $0.windowID == CoordinatorDragGestureTests.source }!
            let targetLeaf = scenario.tree.allLeaves().first { $0.windowID == CoordinatorDragGestureTests.targetWindow }!
            let sourceFrame = layouts[sourceLeaf.node.id]!
            let targetFrame = layouts[targetLeaf.node.id]!

            CoordinatorDragGestureTests.press(
                .realWindow,
                in: scenario,
                modifiers: CoordinatorDragGestureTests.cmdAlt,
                source: CoordinatorDragGestureTests.source
            )
            CoordinatorDragGestureTests.move(
                .realWindow,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideTarget,
                source: CoordinatorDragGestureTests.source
            )
            #expect(scenario.tree.allLeaves().map(\.windowID) == originalOrder)

            let readsBeforeRelease = scenario.log.reads.count
            CoordinatorDragGestureTests.release(
                .realWindow,
                in: scenario,
                cursor: CoordinatorDragGestureTests.insideTarget,
                source: CoordinatorDragGestureTests.source
            )
            scenario.scheduler.flushIfNeeded()

            #expect(
                scenario.log.reads.count > readsBeforeRelease,
                "a real swap requests the next layout even without a window fact"
            )
            #expect(scenario.windowFrame(CoordinatorDragGestureTests.source) == targetFrame)
            #expect(scenario.windowFrame(CoordinatorDragGestureTests.targetWindow) == sourceFrame)
        }

        @Test(
            "a real move or resize fact stays dirty behind the dragging gate and recovers after release",
            arguments: [WindowFactChange.moved(CoordinatorDragGestureTests.source),
                        .resized(CoordinatorDragGestureTests.source)]
        )
        func realGeometryFactWaitsBehindDraggingGate(_ change: WindowFactChange) {
            let scenario = CoordinatorDragGestureTests.makeScenario()
            let originalOrder = scenario.tree.allLeaves().map(\.windowID)
            let sourceLeaf = scenario.tree.allLeaves().first { $0.windowID == CoordinatorDragGestureTests.source }!
            let expectedFrame = scenario.tree.computeLayout(in: scenario.screen)[sourceLeaf.node.id]!
            let displaced = Rect(x: 250, y: 120, width: 300, height: 480)

            scenario.desktop.setPointerLocation(CoordinatorDragGestureTests.insideSource)
            scenario.events.onGesture?(.mouseDown(modifiers: []))
            scenario.moveExternally(CoordinatorDragGestureTests.source, to: displaced)
            scenario.observer.deliver(change)

            let writesWhileWaiting = scenario.log.writes.count
            scenario.scheduler.flushIfNeeded()

            #expect(scenario.tree.allLeaves().map(\.windowID) == originalOrder)
            #expect(scenario.log.writes.count == writesWhileWaiting)
            #expect(scenario.windowFrame(CoordinatorDragGestureTests.source) == displaced)

            scenario.desktop.setPointerLocation(CoordinatorDragGestureTests.gap)
            scenario.events.onGesture?(.mouseUp)
            scenario.scheduler.flushIfNeeded()

            #expect(scenario.windowFrame(CoordinatorDragGestureTests.source) == expectedFrame)
        }

        @Test(
            "a vanished drag source releases the gate for every drag surface and arming state",
            arguments: DragReleaseCase.allCases
        )
        func vanishedSourceReleasesGate(_ dragCase: DragReleaseCase) {
            let scenario = CoordinatorDragGestureTests.makeScenario()

            CoordinatorDragGestureTests.press(
                dragCase.surface,
                in: scenario,
                modifiers: dragCase.modifiers,
                source: CoordinatorDragGestureTests.source
            )
            #expect(scenario.reconcile() == .queued, "fixture: the active drag closes the gate")

            scenario.close(CoordinatorDragGestureTests.source)
            scenario.observer.deliver(.vanished(CoordinatorDragGestureTests.source))

            #expect(
                scenario.reconcile() == .ran,
                "the vanished source must not leave the dragging gate stuck"
            )
        }

        @Test("real and stand-in drags do not open each other's gate early")
        func dragSurfacesShareTheGateWithoutEndingEachOther() {
            let scenario = CoordinatorDragGestureTests.makeScenario()

            scenario.desktop.setPointerLocation(CoordinatorDragGestureTests.insideSource)
            scenario.desktop.setWindowOrder([CoordinatorDragGestureTests.source])
            scenario.events.onGesture?(.mouseDown(modifiers: []))
            scenario.proxyEvents.deliver(
                .dragged(CoordinatorDragGestureTests.source, cursor: CoordinatorDragGestureTests.insideSource)
            )
            scenario.events.onGesture?(.mouseUp)
            #expect(
                scenario.reconcile() == .queued,
                "ending the real drag cannot open the stand-in drag's gate"
            )

            scenario.proxyEvents.deliver(
                .dropRequested(CoordinatorDragGestureTests.source, cursor: CoordinatorDragGestureTests.gap)
            )
            #expect(
                scenario.reconcile() == .ran,
                "the gate opens only after both drags end"
            )

            scenario.proxyEvents.deliver(
                .dragged(CoordinatorDragGestureTests.source, cursor: CoordinatorDragGestureTests.insideSource)
            )
            scenario.events.onGesture?(.mouseDown(modifiers: []))
            scenario.proxyEvents.deliver(
                .dropRequested(CoordinatorDragGestureTests.source, cursor: CoordinatorDragGestureTests.gap)
            )
            #expect(
                scenario.reconcile() == .queued,
                "ending the stand-in drag cannot open the real drag's gate"
            )

            scenario.events.onGesture?(.mouseUp)
            #expect(
                scenario.reconcile() == .ran,
                "the real drag owns the other half of the same gate"
            )
        }

        @Test("activation and Space changes keep their own dirty reasons")
        func nonDragGesturesKeepSpecificDirtyReasons() {
            let scenario = CoordinatorDragGestureTests.makeScenario()
            scenario.scheduler.flushIfNeeded()

            scenario.events.onGesture?(.appActivated)
            let readsAfterActivationReaction = scenario.log.reads.count
            scenario.scheduler.flushIfNeeded()
            #expect(
                scenario.log.reads.count > readsAfterActivationReaction,
                "activation must still request reconcile"
            )

            let readsBeforeSpaceEvent = scenario.log.reads.count
            scenario.events.onGesture?(.spaceChanged)
            #expect(
                scenario.log.reads.count == readsBeforeSpaceEvent,
                "the Space event itself must not run inline"
            )
            scenario.scheduler.flushIfNeeded()
            #expect(
                scenario.log.reads.count > readsBeforeSpaceEvent,
                "the Space change must survive until the next tick"
            )
        }
    }

    struct DragReleaseCase: Sendable, CustomTestStringConvertible {
        let surface: DragSurface
        let modifiers: KeyModifiers
        let description: String

        var testDescription: String { description }

        static let allCases: [DragReleaseCase] = [
            DragReleaseCase(
                surface: .realWindow,
                modifiers: CoordinatorDragGestureTests.cmdAlt,
                description: "armed real window"
            ),
            DragReleaseCase(surface: .realWindow, modifiers: [], description: "unarmed real window"),
            DragReleaseCase(
                surface: .standIn,
                modifiers: CoordinatorDragGestureTests.cmdAlt,
                description: "armed stand-in"
            ),
        ]
    }

    private static let incompleteModifierCases: [IncompleteModifierCase] = [
        IncompleteModifierCase(surface: .realWindow, modifiers: [], description: "real window without modifiers"),
        IncompleteModifierCase(
            surface: .realWindow,
            modifiers: [.command],
            description: "real window with only command"
        ),
        IncompleteModifierCase(
            surface: .realWindow,
            modifiers: [.option],
            description: "real window with only option"
        ),
        IncompleteModifierCase(surface: .standIn, modifiers: [], description: "stand-in without modifiers"),
        IncompleteModifierCase(
            surface: .standIn,
            modifiers: [.command],
            description: "stand-in with only command"
        ),
        IncompleteModifierCase(
            surface: .standIn,
            modifiers: [.option],
            description: "stand-in with only option"
        ),
    ]

    @MainActor
    private static func makeScenario(
        padding: Double = 0,
        extraWindows: [WindowID] = []
    ) -> CoordinatorScenario {
        let ids = [source, targetWindow]
        let windows = (ids + extraWindows).map {
            SharedFixtures.window($0, frame: SharedFixtures.screen, title: "Window \($0.rawValue)")
        }
        let scenario = CoordinatorScenario(
            config: LayoutConfig(padding: LayoutPadding(all: padding), gap: 10),
            windows: windows,
            treeWindowIDs: ids
        )
        scenario.layout()
        scenario.scheduler.flushIfNeeded()
        return scenario
    }

    @MainActor
    private static func press(
        _ surface: DragSurface,
        in scenario: CoordinatorScenario,
        modifiers: KeyModifiers,
        source: WindowID,
        at cursor: Point = insideSource
    ) {
        scenario.desktop.setPointerLocation(cursor)
        scenario.desktop.setWindowOrder([source])
        scenario.events.onGesture?(.mouseDown(modifiers: modifiers))
        if surface == .standIn {
            scenario.proxyEvents.deliver(.dragged(source, cursor: cursor))
        }
    }

    @MainActor
    private static func move(
        _ surface: DragSurface,
        in scenario: CoordinatorScenario,
        cursor: Point,
        source: WindowID
    ) {
        scenario.desktop.setPointerLocation(cursor)
        if surface == .standIn {
            scenario.proxyEvents.deliver(.dragged(source, cursor: cursor))
        }
    }

    @MainActor
    private static func release(
        _ surface: DragSurface,
        in scenario: CoordinatorScenario,
        cursor: Point,
        source: WindowID
    ) {
        scenario.desktop.setPointerLocation(cursor)
        switch surface {
        case .realWindow:
            scenario.events.onGesture?(.mouseUp)
        case .standIn:
            scenario.proxyEvents.deliver(.dropRequested(source, cursor: cursor))
            // 替身松手只结束替身那一半；把真实鼠标移到 gap 松开，避免它对已经换过的树再换一次。
            scenario.desktop.setPointerLocation(gap)
            scenario.events.onGesture?(.mouseUp)
        }
    }
}
