import Testing
import Foundation
import SpoolOS
import SpoolSettings
@testable import SpoolCore

/// 真实窗口与替身拖动都经过协调器的事件 seam。测试只通过注入的桌面端口、可手动拨动的调度器与
/// 公开的 Manual Reconcile 请求观察行为，不直接读取私有 Dirty Mark。
@Suite("Dragging only leaves real window changes dirty")
@MainActor
struct DragReconcileTests {

    private static let screen = SharedFixtures.screen
    private static let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 10)

    private final class FakeObserver: WindowObserving {
        var onChange: ((WindowFactChange) -> Void)?

        func start() {}
        func stop() {}
        func observeApplications(_ pids: [ProcessID]) -> [WindowObservationFailure] { [] }

        func deliver(_ change: WindowFactChange) {
            onChange?(change)
        }
    }

    private final class FakeProxyEventSource: ProxyEventSource {
        var onProxyEvent: ((ManagedWindows.ProxyEvent) -> Void)?

        func deliver(_ event: ManagedWindows.ProxyEvent) {
            onProxyEvent?(event)
        }
    }

    private static func makeCoordinator() -> (
        coordinator: TilingCoordinator,
        desktop: FakeDesktop,
        observer: FakeObserver,
        log: OrderedEventLog,
        events: SystemEventSources,
        proxyEvents: FakeProxyEventSource
    ) {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let observer = FakeObserver()
        let events = SystemEventSources()
        let proxyEvents = FakeProxyEventSource()
        desktop.setDisplays([SharedFixtures.display(id: "main", screen)])

        for id in [WindowID(101), WindowID(102)] {
            let (window, _) = SharedFixtures.window(
                id,
                frame: screen,
                title: "Window \(id.rawValue)"
            )
            desktop.insert(window)
        }

        let coordinator = TilingCoordinator(
            config: config,
            desktop: desktop,
            writer: writer,
            diagnostics: FakeDiagnostics(log: log),
            standIns: nil,
            capture: SystemCapture(),
            observer: observer,
            eventSource: events,
            proxyEventSource: proxyEvents
        )
        return (coordinator, desktop, observer, log, events, proxyEvents)
    }

    private static func installTwoWindowTree(on coordinator: TilingCoordinator) -> ContainerTree {
        let tree = SharedFixtures.twoWindowTree()
        coordinator.tree = tree
        coordinator.applyLayout()
        return tree
    }

    private static func windowOrder(_ tree: ContainerTree) -> [WindowID] {
        tree.allLeaves().map(\.windowID)
    }

    @Test("mouse down and mouse up by themselves neither dirty nor lay out")
    func mouseEdgesDoNotDirtyOrLayout() {
        let (coordinator, desktop, _, log, events, _) = Self.makeCoordinator()
        let tree = Self.installTwoWindowTree(on: coordinator)
        coordinator.scheduler.flushIfNeeded()
        let order = Self.windowOrder(tree)

        desktop.setPointerLocation(Point(x: 250, y: 400))
        desktop.setWindowOrder([WindowID(101)])
        events.onGesture?(.mouseDown(modifiers: []))
        events.onGesture?(.mouseUp)

        let readsAfterMouseUp = log.reads.count
        let writesAfterMouseUp = log.writes.count
        coordinator.scheduler.flushIfNeeded()

        #expect(Self.windowOrder(tree) == order, "starting or ending a drag must not touch the tree")
        #expect(log.reads.count == readsAfterMouseUp, "the gesture must not leave a Dirty Mark")
        #expect(log.writes.count == writesAfterMouseUp, "the gesture must not run a layout pass")
    }

    @Test("an armed drop that hits no container does not request reconcile by itself")
    func armedMissDoesNotDirty() {
        let (coordinator, desktop, _, log, events, _) = Self.makeCoordinator()
        let tree = Self.installTwoWindowTree(on: coordinator)
        coordinator.scheduler.flushIfNeeded()
        let order = Self.windowOrder(tree)

        desktop.setPointerLocation(Point(x: 250, y: 400))
        desktop.setWindowOrder([WindowID(101)])
        events.onGesture?(.mouseDown(modifiers: [.command, .option]))

        // SharedFixtures 的两棵树在 x=495...505 留有 gap；这里没有真实窗口事实。
        desktop.setPointerLocation(Point(x: 500, y: 400))
        events.onGesture?(.mouseUp)

        let readsAfterMouseUp = log.reads.count
        let writesAfterMouseUp = log.writes.count
        coordinator.scheduler.flushIfNeeded()

        #expect(Self.windowOrder(tree) == order, "a miss must leave the tree untouched")
        #expect(log.reads.count == readsAfterMouseUp, "a missed drop must not leave a Dirty Mark")
        #expect(log.writes.count == writesAfterMouseUp, "a missed drop must not trigger layout writes")
    }

    @Test("an armed drag keeps the tree still and lays out once after a successful drop")
    func armedHitSwapsOnlyAtRelease() {
        let (coordinator, desktop, observer, log, events, _) = Self.makeCoordinator()
        let tree = Self.installTwoWindowTree(on: coordinator)
        let originalOrder = Self.windowOrder(tree)
        let leftFrame = tree.computeLayout(in: Self.screen)[tree.allLeaves()[0].node.id]!
        let rightFrame = tree.computeLayout(in: Self.screen)[tree.allLeaves()[1].node.id]!

        desktop.setPointerLocation(Point(x: 250, y: 400))
        desktop.setWindowOrder([WindowID(101)])
        events.onGesture?(.mouseDown(modifiers: [.command, .option]))

        desktop.moveExternally(
            WindowID(101),
            to: Rect(x: 250, y: 100, width: 300, height: 500)
        )
        observer.deliver(.moved(WindowID(101)))
        coordinator.scheduler.setNeedsLayout()
        let writesBeforeRelease = log.writes.count
        coordinator.scheduler.flushIfNeeded()

        #expect(Self.windowOrder(tree) == originalOrder, "moving over a target must not change the tree")
        #expect(log.writes.count == writesBeforeRelease, "a tick during the drag must not write windows")

        desktop.setPointerLocation(Point(x: 750, y: 400))
        events.onGesture?(.mouseUp)

        #expect(Self.windowOrder(tree) == [WindowID(102), WindowID(101)], "only the hit drop swaps slots")

        coordinator.scheduler.flushIfNeeded()
        #expect(desktop.window(WindowID(101))?.frame == rightFrame)
        #expect(desktop.window(WindowID(102))?.frame == leftFrame)
    }

    @Test(
        "a real move or resize fact stays dirty behind the dragging gate and recovers after release",
        arguments: [WindowFactChange.moved(WindowID(101)), .resized(WindowID(101))]
    )
    func realGeometryFactWaitsBehindDraggingGate(_ change: WindowFactChange) {
        let (coordinator, desktop, observer, log, events, _) = Self.makeCoordinator()
        let tree = Self.installTwoWindowTree(on: coordinator)
        let order = Self.windowOrder(tree)
        let leftLeaf = tree.allLeaves()[0].node
        let expected = tree.computeLayout(in: Self.screen)[leftLeaf.id]!
        let displaced = Rect(x: 250, y: 120, width: 300, height: 480)

        desktop.setPointerLocation(Point(x: 250, y: 400))
        events.onGesture?(.mouseDown(modifiers: []))
        desktop.moveExternally(WindowID(101), to: displaced)
        observer.deliver(change)

        let writesWhileWaiting = log.writes.count
        coordinator.scheduler.flushIfNeeded()

        #expect(Self.windowOrder(tree) == order, "a real move fact must not rearrange the tree")
        #expect(log.writes.count == writesWhileWaiting, "the closed dragging gate must block every layout write")
        #expect(desktop.window(WindowID(101))?.frame == displaced)

        desktop.setPointerLocation(Point(x: 500, y: 400))
        events.onGesture?(.mouseUp)
        coordinator.scheduler.flushIfNeeded()

        #expect(desktop.window(WindowID(101))?.frame == expected, "the next open tick pulls the window back")
    }

    @Test("a vanished dragged window releases the gate so Manual Reconcile can run")
    func vanishedDraggedWindowReleasesGate() {
        let (coordinator, desktop, observer, _, events, _) = Self.makeCoordinator()
        _ = Self.installTwoWindowTree(on: coordinator)

        desktop.setPointerLocation(Point(x: 250, y: 400))
        desktop.setWindowOrder([WindowID(101)])
        events.onGesture?(.mouseDown(modifiers: [.command, .option]))
        #expect(coordinator.requestReconcile() == .queued, "fixture: the active drag closes the gate")

        desktop.close(WindowID(101))
        observer.deliver(.vanished(WindowID(101)))

        #expect(coordinator.requestReconcile() == .ran, "the vanished window must not leave the gate stuck")
    }

    @Test("a vanished unarmed drag source also releases the gate")
    func vanishedUnarmedDragSourceReleasesGate() {
        let (coordinator, desktop, observer, _, events, _) = Self.makeCoordinator()
        _ = Self.installTwoWindowTree(on: coordinator)

        desktop.setPointerLocation(Point(x: 250, y: 400))
        desktop.setWindowOrder([WindowID(101)])
        events.onGesture?(.mouseDown(modifiers: []))
        #expect(coordinator.requestReconcile() == .queued, "fixture: every real drag closes the gate")

        desktop.close(WindowID(101))
        observer.deliver(.vanished(WindowID(101)))

        #expect(
            coordinator.requestReconcile() == .ran,
            "a source that vanished during an unarmed drag must not leave the dragging gate stuck"
        )
    }

    @Test("real and stand-in drags do not open each other's gate early")
    func standInAndRealDragsShareTheGateWithoutEndingEachOther() {
        let (coordinator, desktop, _, _, events, proxyEvents) = Self.makeCoordinator()
        _ = Self.installTwoWindowTree(on: coordinator)
        let source = WindowID(101)
        let inside = Point(x: 250, y: 400)
        let gap = Point(x: 500, y: 400)

        desktop.setPointerLocation(inside)
        desktop.setWindowOrder([source])
        events.onGesture?(.mouseDown(modifiers: []))
        proxyEvents.deliver(.dragged(source, cursor: inside))
        events.onGesture?(.mouseUp)
        #expect(coordinator.requestReconcile() == .queued, "ending the real drag cannot open the stand-in drag's gate")

        proxyEvents.deliver(.dropRequested(source, cursor: gap))
        #expect(coordinator.requestReconcile() == .ran, "the gate opens only after both drags end")

        proxyEvents.deliver(.dragged(source, cursor: inside))
        events.onGesture?(.mouseDown(modifiers: []))
        proxyEvents.deliver(.dropRequested(source, cursor: gap))
        #expect(coordinator.requestReconcile() == .queued, "ending the stand-in drag cannot open the real drag's gate")

        events.onGesture?(.mouseUp)
        #expect(coordinator.requestReconcile() == .ran, "the real drag owns the other half of the same gate")
    }

    @Test("a vanished stand-in source releases both halves of the shared gate")
    func vanishedStandInSourceReleasesGate() {
        let (coordinator, desktop, observer, _, events, proxyEvents) = Self.makeCoordinator()
        _ = Self.installTwoWindowTree(on: coordinator)
        let source = WindowID(101)
        let inside = Point(x: 250, y: 400)

        desktop.setPointerLocation(inside)
        desktop.setWindowOrder([source])
        events.onGesture?(.mouseDown(modifiers: []))
        proxyEvents.deliver(.dragged(source, cursor: inside))
        #expect(coordinator.requestReconcile() == .queued, "fixture: a stand-in drag closes the gate")

        desktop.close(source)
        observer.deliver(.vanished(source))

        #expect(coordinator.requestReconcile() == .ran, "the stand-in source vanished, so no drag remains")
    }

    @Test("an unarmed drag never swaps when released over another container")
    func unarmedDragCannotSwap() {
        let (coordinator, desktop, _, log, events, _) = Self.makeCoordinator()
        let tree = Self.installTwoWindowTree(on: coordinator)
        let order = Self.windowOrder(tree)

        desktop.setPointerLocation(Point(x: 250, y: 400))
        events.onGesture?(.mouseDown(modifiers: []))
        desktop.setPointerLocation(Point(x: 750, y: 400))
        events.onGesture?(.mouseUp)

        let readsAfterMouseUp = log.reads.count
        coordinator.scheduler.flushIfNeeded()

        #expect(Self.windowOrder(tree) == order, "only a press-time armed drag may swap")
        #expect(log.reads.count == readsAfterMouseUp, "an unarmed release adds no reconcile request")
    }

    @Test("a stand-in drag without cmd+alt keeps the tree unchanged")
    func unarmedStandInDragCannotSwap() {
        let (coordinator, desktop, _, _, events, proxyEvents) = Self.makeCoordinator()
        let tree = Self.installTwoWindowTree(on: coordinator)
        let order = Self.windowOrder(tree)
        let source = WindowID(101)
        let target = Point(x: 750, y: 400)

        desktop.setPointerLocation(Point(x: 250, y: 400))
        events.onGesture?(.mouseDown(modifiers: []))
        proxyEvents.deliver(.dragged(source, cursor: target))
        proxyEvents.deliver(.dropRequested(source, cursor: target))

        #expect(Self.windowOrder(tree) == order, "a proxy drag needs the same press-time cmd+alt gate as a real drag")
    }

    @Test("a stand-in drag armed at mouse down still swaps on release")
    func armedStandInDragCanSwap() {
        let (coordinator, desktop, _, _, events, proxyEvents) = Self.makeCoordinator()
        let tree = Self.installTwoWindowTree(on: coordinator)
        let order = Self.windowOrder(tree)
        let source = WindowID(101)
        let target = Point(x: 750, y: 400)

        desktop.setPointerLocation(Point(x: 250, y: 400))
        events.onGesture?(.mouseDown(modifiers: [.command, .option]))
        proxyEvents.deliver(.dragged(source, cursor: target))
        proxyEvents.deliver(.dropRequested(source, cursor: target))

        #expect(Self.windowOrder(tree) == [order[1], order[0]], "an armed proxy drag keeps the swap behavior")
    }

    @Test("a successful drop requests the next layout even without a window fact")
    func successfulDropRequestsLayoutWithoutFact() {
        let (coordinator, desktop, _, log, events, _) = Self.makeCoordinator()
        let tree = Self.installTwoWindowTree(on: coordinator)
        let leftFrame = tree.computeLayout(in: Self.screen)[tree.allLeaves()[0].node.id]!
        let rightFrame = tree.computeLayout(in: Self.screen)[tree.allLeaves()[1].node.id]!

        desktop.setPointerLocation(Point(x: 250, y: 400))
        desktop.setWindowOrder([WindowID(101)])
        events.onGesture?(.mouseDown(modifiers: [.command, .option]))
        desktop.setPointerLocation(Point(x: 750, y: 400))
        events.onGesture?(.mouseUp)

        let readsAfterDrop = log.reads.count
        coordinator.scheduler.flushIfNeeded()

        #expect(log.reads.count > readsAfterDrop, "the real tree change must leave one reconcile request")
        #expect(desktop.window(WindowID(101))?.frame == rightFrame)
        #expect(desktop.window(WindowID(102))?.frame == leftFrame)
    }

    @Test("activation and Space changes keep their own dirty reasons")
    func nonDragGesturesKeepSpecificDirtyReasons() {
        let (coordinator, _, _, log, events, _) = Self.makeCoordinator()
        _ = Self.installTwoWindowTree(on: coordinator)
        coordinator.scheduler.flushIfNeeded()

        events.onGesture?(.appActivated)
        let readsAfterActivationReaction = log.reads.count
        coordinator.scheduler.flushIfNeeded()
        #expect(log.reads.count > readsAfterActivationReaction, "activation must still request reconcile")

        let readsBeforeSpaceEvent = log.reads.count
        events.onGesture?(.spaceChanged)
        #expect(log.reads.count == readsBeforeSpaceEvent, "the Space event itself must not run inline")
        coordinator.scheduler.flushIfNeeded()
        #expect(log.reads.count > readsBeforeSpaceEvent, "the Space change must survive until the next tick")
    }
}
