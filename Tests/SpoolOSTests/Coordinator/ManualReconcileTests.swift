import Testing
import Foundation
import SpoolOS
import SpoolSettings
@testable import SpoolCore

/// Manual Reconcile as one coordinator command: the request crosses the scheduler gates, performs a
/// complete tick, and returns the outcome the user sees. The scenarios share `CoordinatorScenario` instead
/// of rebuilding the desktop and port wiring in every test.
@Suite("Coordinator manual reconcile")
struct ManualReconcileTests {

    private static let screen = SharedFixtures.screen
    private static let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 0)

    @MainActor
    private static func makeScenario(windowIDs: [WindowID] = [201, 202]) -> CoordinatorScenario {
        CoordinatorScenario(
            screen: screen,
            config: config,
            windows: windowIDs.map {
                SharedFixtures.window($0, frame: screen, title: "Window \($0.rawValue)")
            },
            treeWindowIDs: windowIDs
        )
    }

    @MainActor
    private static func installTwoWindowTree(
        on scenario: CoordinatorScenario,
        windowA: WindowID = WindowID(201),
        windowB: WindowID = WindowID(202)
    ) -> (root: ContainerNode, leafA: ContainerNode) {
        let leafA = ContainerNode.leaf(windowID: windowA)
        let leafB = ContainerNode.leaf(windowID: windowB)
        let root = ContainerNode.split(
            orientation: .horizontal,
            children: [leafA, leafB],
            ratios: [0.35, 0.65]
        )
        scenario.tree.setRoot(root)
        scenario.tree.focusedNodeID = leafA.id
        scenario.layout()
        return (root, leafA)
    }

    private static func expectedFrame(_ leaf: ContainerNode, in tree: ContainerTree) -> Rect {
        tree.computeLayout(in: screen)[leaf.id]!
    }

    @Test("gates open: request returns ran and corrects geometry before returning")
    @MainActor
    func gatesOpenRunsBeforeReturning() {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        let installed = Self.installTwoWindowTree(on: scenario)
        let expected = Self.expectedFrame(installed.leafA, in: scenario.tree)
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 120, y: expected.y, width: expected.width, height: expected.height)
        )

        #expect(scenario.reconcile() == .ran)
        #expect(scenario.windowFrame(a) == expected, "the request must finish the layout before it returns")
    }

    @Test("a new member is reconciled and laid out before request returns ran")
    @MainActor
    func membershipChangeFinishesTickBeforeReturning() throws {
        let a = WindowID(201)
        let b = WindowID(202)
        let c = WindowID(203)
        let scenario = Self.makeScenario()
        let installed = Self.installTwoWindowTree(on: scenario)
        let newWindow = SharedFixtures.window(c, frame: Self.screen, title: "C")
        scenario.desktop.insert(newWindow.live, limits: newWindow.limits)

        #expect(scenario.reconcile() == .ran)
        #expect(scenario.tree.root?.id == installed.root.id, "membership reconciliation must extend the existing tree")
        #expect(scenario.tree.root?.ratios == [0.35, 0.65])

        let leaf = try #require(scenario.tree.findLeaf(by: c))
        let expected = try #require(scenario.tree.computeLayout(in: Self.screen)[leaf.id])
        #expect(scenario.windowFrame(c) == expected, "the same tick must lay out the newly reconciled member")
        #expect(scenario.tree.contains(windowID: a))
        #expect(scenario.tree.contains(windowID: b))
    }

    @Test("manual reconcile preserves root identity, slots, nesting, and ratios")
    @MainActor
    func preservesExistingTree() {
        let a = WindowID(201)
        let b = WindowID(202)
        let c = WindowID(203)
        let scenario = Self.makeScenario(windowIDs: [a, b, c])
        let leafA = ContainerNode.leaf(windowID: a)
        let inner = ContainerNode.split(
            orientation: .vertical,
            children: [ContainerNode.leaf(windowID: b), ContainerNode.leaf(windowID: c)],
            ratios: [0.4, 0.6]
        )
        let root = ContainerNode.split(
            orientation: .horizontal,
            children: [leafA, inner],
            ratios: [0.3, 0.7]
        )
        scenario.tree.setRoot(root)
        scenario.tree.focusedNodeID = leafA.id
        scenario.layout()

        let expected = Self.expectedFrame(leafA, in: scenario.tree)
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 80, y: expected.y, width: expected.width, height: expected.height)
        )

        #expect(scenario.reconcile() == .ran)
        #expect(scenario.tree.root == root, "Manual Reconcile must not rebuild the tree from window z-order")
        #expect(scenario.tree.root?.ratios == [0.3, 0.7])
        #expect(scenario.tree.root?.children[1].ratios == [0.4, 0.6])
        #expect(scenario.windowFrame(a) == expected)
    }

    @Test("manual reconcile retries a window after two unconfirmed timed passes gave up")
    @MainActor
    func manualReconcileRetriesAfterGiveUp() {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        let installed = Self.installTwoWindowTree(on: scenario)
        let expected = Self.expectedFrame(installed.leafA, in: scenario.tree)
        let displaced = Rect(x: expected.x + 120, y: expected.y, width: expected.width, height: expected.height)

        scenario.moveExternally(a, to: displaced)
        scenario.desktop.clampFrame(a, to: displaced)
        scenario.coordinator.scheduler.setNeedsLayout()
        scenario.coordinator.scheduler.flushIfNeeded()
        scenario.coordinator.scheduler.setNeedsLayout()
        scenario.coordinator.scheduler.flushIfNeeded()
        #expect(scenario.windowFrame(a) == displaced, "fixture: the system kept the window displaced")

        scenario.desktop.clearClampedFrame(a)
        let writesBefore = scenario.log.writes.filter { $0.kind == .place && $0.windowID == a }.count
        #expect(scenario.reconcile() == .ran)
        #expect(
            scenario.log.writes.filter { $0.kind == .place && $0.windowID == a }.count == writesBefore + 1,
            "Manual Reconcile must issue one fresh placement write after give-up"
        )
        #expect(scenario.windowFrame(a) == expected)
    }

    @Test(
        "a closed gate queues without writes and opening it makes the next tick run once",
        arguments: [LayoutScheduler.Gate.settling, .dragging]
    )
    @MainActor
    func closedGateQueues(gate: LayoutScheduler.Gate) {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        let installed = Self.installTwoWindowTree(on: scenario)
        let expected = Self.expectedFrame(installed.leafA, in: scenario.tree)
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )

        scenario.coordinator.scheduler.setGate(gate, open: false)
        let writesBefore = scenario.log.writes.count
        #expect(scenario.reconcile() == .queued)
        #expect(scenario.log.writes.count == writesBefore, "a queued request must not write while its gate is closed")
        #expect(scenario.windowFrame(a) != expected)

        scenario.coordinator.scheduler.setGate(gate, open: true)
        scenario.coordinator.scheduler.flushIfNeeded()
        #expect(scenario.windowFrame(a) == expected)

        let writesAfter = scenario.log.writes.count
        scenario.coordinator.scheduler.flushIfNeeded()
        #expect(scenario.log.writes.count == writesAfter, "the queued dirty mark executes once, not once per request")
    }

    @Test("repeated requests behind both gates coalesce into one tick")
    @MainActor
    func bothGatesCoalesceRepeatedRequests() {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        let installed = Self.installTwoWindowTree(on: scenario)
        let expected = Self.expectedFrame(installed.leafA, in: scenario.tree)
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )

        scenario.coordinator.scheduler.setGate(.settling, open: false)
        scenario.coordinator.scheduler.setGate(.dragging, open: false)
        let writesBefore = scenario.log.writes.count
        #expect(scenario.reconcile() == .queued)
        #expect(scenario.reconcile() == .queued)
        #expect(scenario.reconcile() == .queued)
        #expect(scenario.log.writes.count == writesBefore)

        scenario.coordinator.scheduler.setGate(.settling, open: true)
        scenario.coordinator.scheduler.flushIfNeeded()
        #expect(scenario.log.writes.count == writesBefore, "one open gate is not enough")

        scenario.coordinator.scheduler.setGate(.dragging, open: true)
        scenario.coordinator.scheduler.flushIfNeeded()
        #expect(scenario.windowFrame(a) == expected)

        let writesAfter = scenario.log.writes.count
        scenario.coordinator.scheduler.flushIfNeeded()
        #expect(scenario.log.writes.count == writesAfter, "three queued requests must execute once")
    }

    @Test("paused tiling returns disabled without reads or writes")
    @MainActor
    func pausedReturnsDisabled() {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        let installed = Self.installTwoWindowTree(on: scenario)
        let expected = Self.expectedFrame(installed.leafA, in: scenario.tree)
        scenario.coordinator.toggleEnabled()
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )
        let readsBefore = scenario.log.reads.count
        let writesBefore = scenario.log.writes.count

        #expect(scenario.reconcile() == .disabled)
        #expect(scenario.log.reads.count == readsBefore, "disabled must not read the desktop")
        #expect(scenario.log.writes.count == writesBefore, "disabled must not write the desktop")
        #expect(scenario.windowFrame(a) != expected)
    }

    @Test("a window fact arriving during manual reconcile stays queued for the next tick")
    @MainActor
    func factArrivingDuringReconcileSurvives() throws {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        let installed = Self.installTwoWindowTree(on: scenario)
        let expected = Self.expectedFrame(installed.leafA, in: scenario.tree)
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )

        scenario.whenNextPlace {
            scenario.emitWindowFact(.moved(a))
        }
        #expect(scenario.reconcile() == .ran)
        scenario.whenNextPlace(nil)

        let readsAfterManualPass = scenario.log.reads.count
        scenario.coordinator.scheduler.flushIfNeeded()
        #expect(
            scenario.log.reads.count > readsAfterManualPass,
            "the fact delivered inside the pass must remain dirty for the following tick"
        )
    }

    @Test("an event before manual reconcile leads to one correction, not a duplicate refresh")
    @MainActor
    func eventBeforeRequestDoesNotDuplicate() {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        let installed = Self.installTwoWindowTree(on: scenario)
        let expected = Self.expectedFrame(installed.leafA, in: scenario.tree)
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )
        scenario.emitWindowFact(.moved(a))

        let writesBefore = scenario.log.writes.filter { $0.kind == .place && $0.windowID == a }.count
        #expect(scenario.reconcile() == .ran)
        let places = scenario.log.writes.filter { $0.kind == .place && $0.windowID == a }.count
        #expect(places == writesBefore + 1)
        #expect(scenario.windowFrame(a) == expected)

        scenario.coordinator.scheduler.flushIfNeeded()
        #expect(scenario.log.writes.filter { $0.kind == .place && $0.windowID == a }.count == places)
    }
}
