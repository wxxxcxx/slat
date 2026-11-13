import Testing
import Foundation
import SpoolOS
import SpoolSettings
@testable import SpoolCore

/// Manual Reconcile 的公开命令 seam：请求一趟完整 `Reconcile / Sync Tick`，结果由调度器判定。
///
/// Tracing:
/// - `Sources/SpoolCore/TilingCoordinator.swift` — 公开的 `requestReconcile()`。
/// - `Sources/SpoolCore/Runtime/LayoutScheduler.swift` — 闸门/dirty mark 的唯一判定处。
/// - `.scratch/manual-reconcile/spec.md` — “协调器与调度器测试”1–10。
///
/// 这些测试走完整协调器与注入的桌面端口，而不是数私有脏标记：用户能观察到的是返回状态与窗口几何，
/// 调度器内部的 dirty 只通过“下一趟是否执行”间接证明。
@Suite("Manual reconcile requests a full sync tick")
struct ManualReconcileTests {

    private static let screen = Rect(x: 0, y: 0, width: 1_000, height: 800)
    private static let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 0)

    private final class FakeObserver: WindowObserving {
        var onChange: ((WindowFactChange) -> Void)?

        func start() {}
        func stop() {}
        func observeApplications(_ pids: [ProcessID]) -> [WindowObservationFailure] { [] }
    }

    private static func window(_ id: WindowID) -> LiveWindow {
        let facts = Window(
            id: id,
            pid: ProcessID(77),
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            cgBounds: screen
        )
        return LiveWindow(
            facts: facts,
            frame: screen,
            title: "Window \(id.rawValue)",
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
    }

    @MainActor
    private static func makeCoordinator() -> (TilingCoordinator, FakeDesktop, FakeObserver, OrderedEventLog) {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let observer = FakeObserver()
        desktop.setDisplays([SharedFixtures.display(id: "main", screen)])
        desktop.insert(window(WindowID(201)))
        desktop.insert(window(WindowID(202)))

        let coordinator = TilingCoordinator(
            config: config,
            desktop: desktop,
            writer: writer,
            diagnostics: FakeDiagnostics(log: log),
            observer: observer
        )
        return (coordinator, desktop, observer, log)
    }

    @MainActor
    private static func installTwoWindowTree(
        on coordinator: TilingCoordinator,
        windowA: WindowID = WindowID(201),
        windowB: WindowID = WindowID(202)
    ) -> (tree: ContainerTree, root: ContainerNode, leafA: ContainerNode) {
        let leafA = ContainerNode.leaf(windowID: windowA)
        let leafB = ContainerNode.leaf(windowID: windowB)
        let root = ContainerNode.split(
            orientation: .horizontal,
            children: [leafA, leafB],
            ratios: [0.35, 0.65]
        )
        let tree = ContainerTree(config: Self.config)
        tree.setRoot(root)
        tree.focusedNodeID = leafA.id
        coordinator.tree = tree
        coordinator.applyLayout()
        return (tree, root, leafA)
    }

    private static func expectedFrame(_ leaf: ContainerNode, in tree: ContainerTree) -> Rect {
        tree.computeLayout(in: screen)[leaf.id]!
    }

    /// 两扇闸门全开：请求不能伪装成“只查脏标记”，必须在返回前完成成员对账和布局写入。
    @Test("gates open: requestReconcile returns ran and corrects geometry before returning")
    @MainActor
    func gatesOpenRunsBeforeReturning() {
        let (coordinator, desktop, _, _) = Self.makeCoordinator()
        let a = WindowID(201)
        let installed = Self.installTwoWindowTree(on: coordinator)

        let expected = Self.expectedFrame(installed.leafA, in: installed.tree)
        let displaced = Rect(x: expected.x + 120, y: expected.y, width: expected.width, height: expected.height)
        desktop.moveExternally(a, to: displaced)

        #expect(coordinator.requestReconcile() == .ran)
        #expect(desktop.window(a)?.frame == expected, "the request must finish the full tick before it returns")
    }

    @Test("manual reconcile retries a window after two unconfirmed timed passes gave up")
    @MainActor
    func manualReconcileRetriesAfterGiveUp() {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        let a = WindowID(201)
        let installed = Self.installTwoWindowTree(on: coordinator)
        let expected = Self.expectedFrame(installed.leafA, in: installed.tree)
        let displaced = Rect(x: expected.x + 120, y: expected.y, width: expected.width, height: expected.height)

        // Two timed passes see the same effect disagree with the live frame and reach the give-up limit.
        desktop.moveExternally(a, to: displaced)
        desktop.clampFrame(a, to: displaced)
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()
        #expect(desktop.window(a)?.frame == displaced, "fixture: the system kept the window displaced")

        // The user explicitly asks for the same effect again. That request must retry, not inherit the
        // timed path's give-up decision.
        desktop.clearClampedFrame(a)
        let writesBefore = log.writes.filter { $0.kind == .place && $0.windowID == a }.count
        #expect(coordinator.requestReconcile() == .ran)
        #expect(
            log.writes.filter { $0.kind == .place && $0.windowID == a }.count == writesBefore + 1,
            "Manual Reconcile must issue one fresh placement write after give-up"
        )
        #expect(desktop.window(a)?.frame == expected, "the explicit request must pull the window back")
    }

    @Test("a pending Space change reconciles membership and lays it out before returning ran")
    @MainActor
    func pendingSpaceChangeFinishesFullTick() throws {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        _ = Self.installTwoWindowTree(on: coordinator)

        func show(_ space: SpaceID) {
            desktop.setDisplays([
                DisplayInfo(
                    id: DisplayID("main"),
                    frame: Self.screen,
                    visibleFrame: Self.screen,
                    menuBarHeight: 0,
                    spaces: [SpaceID(1), SpaceID(2)],
                    currentSpace: space,
                    name: "main",
                    isActive: true
                )
            ])
        }

        // Visit Space 2 once, then return to Space 1. Both requests leave behind an initialized tree for
        // Space 2; flush the buggy path's follow-up mark so the final request starts from a clean slate.
        show(SpaceID(2))
        #expect(coordinator.requestReconcile() == .ran)
        coordinator.scheduler.flushIfNeeded()
        show(SpaceID(1))
        #expect(coordinator.requestReconcile() == .ran)
        coordinator.scheduler.flushIfNeeded()

        let newWindow = WindowID(203)
        show(SpaceID(2))
        desktop.insert(Self.window(newWindow))
        #expect(coordinator.requestReconcile() == .ran)

        #expect(coordinator.tree.contains(windowID: newWindow), "membership must be reconciled before ran returns")
        let leaf = try #require(coordinator.tree.findLeaf(by: newWindow))
        let expected = try #require(coordinator.tree.computeLayout(in: Self.screen)[leaf.id])
        #expect(desktop.window(newWindow)?.frame == expected, "SyncTick must lay out the newly reconciled member")

        let readsAfterRequest = log.reads.count
        coordinator.scheduler.flushIfNeeded()
        #expect(log.reads.count == readsAfterRequest, "ran must not leave the Space adoption half-finished for another tick")
    }

    @Test("manual reconcile preserves root identity, slots, nesting, and ratios")
    @MainActor
    func preservesExistingTree() {
        let (coordinator, desktop, _, _) = Self.makeCoordinator()
        desktop.insert(Self.window(WindowID(203)))
        let a = WindowID(201)
        let leafA = ContainerNode.leaf(windowID: a)
        let leafB = ContainerNode.leaf(windowID: WindowID(202))
        let inner = ContainerNode.split(
            orientation: .vertical,
            children: [leafB, ContainerNode.leaf(windowID: WindowID(203))],
            ratios: [0.4, 0.6]
        )
        let root = ContainerNode.split(
            orientation: .horizontal,
            children: [leafA, inner],
            ratios: [0.3, 0.7]
        )
        let tree = ContainerTree(config: Self.config)
        tree.setRoot(root)
        tree.focusedNodeID = leafA.id
        coordinator.tree = tree
        coordinator.applyLayout()

        let expected = Self.expectedFrame(leafA, in: tree)
        desktop.moveExternally(
            a,
            to: Rect(x: expected.x + 80, y: expected.y, width: expected.width, height: expected.height)
        )

        #expect(coordinator.requestReconcile() == .ran)
        #expect(coordinator.tree.root == root, "Manual Reconcile must not rebuild the tree from window z-order")
        #expect(coordinator.tree.root?.ratios == [0.3, 0.7])
        #expect(coordinator.tree.root?.children[1].ratios == [0.4, 0.6])
        #expect(desktop.window(a)?.frame == expected)
    }

    @Test("manual reconcile adds a new window without rebuilding the existing tree")
    @MainActor
    func membershipChangePreservesTree() {
        let (coordinator, desktop, _, _) = Self.makeCoordinator()
        let installed = Self.installTwoWindowTree(on: coordinator)
        let newWindow = WindowID(203)
        desktop.insert(Self.window(newWindow))

        #expect(coordinator.requestReconcile() == .ran)
        #expect(coordinator.tree.root?.id == installed.root.id, "a new member must be inserted into the existing tree")
        #expect(coordinator.tree.root?.ratios == [0.35, 0.65])
        #expect(coordinator.tree.contains(windowID: newWindow))
    }

    @Test("settling gate queues without writes; opening it makes the next tick run exactly once")
    @MainActor
    func settlingGateQueues() {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        let a = WindowID(201)
        let installed = Self.installTwoWindowTree(on: coordinator)
        let expected = Self.expectedFrame(installed.leafA, in: installed.tree)
        desktop.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )

        coordinator.scheduler.setGate(.settling, open: false)
        let writesBefore = log.writes.count
        #expect(coordinator.requestReconcile() == .queued)
        #expect(log.writes.count == writesBefore, "a queued request must not write while the gate is closed")
        #expect(desktop.window(a)?.frame != expected)

        coordinator.scheduler.setGate(.settling, open: true)
        coordinator.scheduler.flushIfNeeded()
        #expect(desktop.window(a)?.frame == expected)

        let writesAfter = log.writes.count
        coordinator.scheduler.flushIfNeeded()
        #expect(log.writes.count == writesAfter, "the queued dirty mark is one boolean, not one request per retry")
    }

    @Test("dragging gate queues without writes; opening it makes the next tick run exactly once")
    @MainActor
    func draggingGateQueues() {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        let a = WindowID(201)
        let installed = Self.installTwoWindowTree(on: coordinator)
        let expected = Self.expectedFrame(installed.leafA, in: installed.tree)
        desktop.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )

        coordinator.scheduler.setGate(.dragging, open: false)
        let writesBefore = log.writes.count
        #expect(coordinator.requestReconcile() == .queued)
        #expect(log.writes.count == writesBefore)
        #expect(desktop.window(a)?.frame != expected)

        coordinator.scheduler.setGate(.dragging, open: true)
        coordinator.scheduler.flushIfNeeded()
        #expect(desktop.window(a)?.frame == expected)

        let writesAfter = log.writes.count
        coordinator.scheduler.flushIfNeeded()
        #expect(log.writes.count == writesAfter)
    }

    @Test("both gates queue, and repeated requests coalesce into one tick")
    @MainActor
    func bothGatesCoalesceRepeatedRequests() {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        let a = WindowID(201)
        let installed = Self.installTwoWindowTree(on: coordinator)
        let expected = Self.expectedFrame(installed.leafA, in: installed.tree)
        desktop.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )

        coordinator.scheduler.setGate(.settling, open: false)
        coordinator.scheduler.setGate(.dragging, open: false)
        let writesBefore = log.writes.count
        #expect(coordinator.requestReconcile() == .queued)
        #expect(coordinator.requestReconcile() == .queued)
        #expect(coordinator.requestReconcile() == .queued)
        #expect(log.writes.count == writesBefore)

        coordinator.scheduler.setGate(.settling, open: true)
        coordinator.scheduler.flushIfNeeded()
        #expect(log.writes.count == writesBefore, "one open gate is not enough")

        coordinator.scheduler.setGate(.dragging, open: true)
        coordinator.scheduler.flushIfNeeded()
        #expect(desktop.window(a)?.frame == expected)

        let writesAfter = log.writes.count
        coordinator.scheduler.flushIfNeeded()
        #expect(log.writes.count == writesAfter, "three queued requests must execute once, not three times")
    }

    @Test("hiding a tiled window removes its slot and lets the visible sibling fill the screen")
    @MainActor
    func hiddenTiledWindowIsRemovedAndSiblingExpands() {
        let (coordinator, desktop, _, _) = Self.makeCoordinator()
        let hidden = WindowID(201)
        let visible = WindowID(202)
        _ = Self.installTwoWindowTree(on: coordinator)
        desktop.setHidden(true, for: hidden)

        #expect(coordinator.requestReconcile() == .ran)
        #expect(!coordinator.tree.contains(windowID: hidden), "a hidden tiled window must not keep an empty leaf")
        #expect(coordinator.tree.allWindowIDs == [visible], "only the visible sibling may remain in the tree")
        #expect(desktop.window(visible)?.frame == Self.screen, "the remaining window must fill the released space")

        desktop.setHidden(false, for: hidden)
        #expect(coordinator.requestReconcile() == .ran)
        #expect(coordinator.tree.contains(windowID: hidden), "unhiding the app must make its window manageable again")
    }

    @Test("minimizing a tiled window removes its slot and restoring it re-admits the window")
    @MainActor
    func minimizedTiledWindowReleasesAndRejoinsTheTree() {
        let (coordinator, desktop, _, _) = Self.makeCoordinator()
        let minimized = WindowID(201)
        let visible = WindowID(202)
        _ = Self.installTwoWindowTree(on: coordinator)
        desktop.setMinimized(true, for: minimized)

        #expect(coordinator.requestReconcile() == .ran)
        #expect(!coordinator.tree.contains(windowID: minimized), "a minimized window must not keep an empty leaf")
        #expect(desktop.window(visible)?.frame == Self.screen, "the remaining window must fill the released space")

        desktop.setMinimized(false, for: minimized)
        #expect(coordinator.requestReconcile() == .ran)
        #expect(coordinator.tree.contains(windowID: minimized), "restoring the window must re-admit it")
    }

    @Test("an open window that leaves the screen with no readable Space releases its slot")
    @MainActor
    func closedToBackgroundWindowReleasesAndRejoinsTheTree() {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        let backgrounded = WindowID(201)
        let visible = WindowID(202)
        _ = Self.installTwoWindowTree(on: coordinator)
        desktop.setOnScreen(false, for: backgrounded)
        desktop.setSpaces([], for: backgrounded)

        #expect(coordinator.requestReconcile() == .ran)
        #expect(!coordinator.tree.contains(windowID: backgrounded), "an off-screen window with no Space must not reserve a leaf")
        #expect(desktop.window(visible)?.frame == Self.screen, "the remaining window must fill the released space")
        #expect(!log.diagnostics.contains { $0.level == .fault }, "closing a window to the background is not an invariant break")

        desktop.setOnScreen(true, for: backgrounded)
        desktop.setSpaces([SpaceID(1)], for: backgrounded)
        #expect(coordinator.requestReconcile() == .ran)
        #expect(coordinator.tree.contains(windowID: backgrounded), "the window must rejoin when its current Space becomes readable")
    }

    @Test("an unresolved off-screen window still assigned to this Space releases its slot")
    @MainActor
    func unaddressableCurrentSpaceWindowReleasesAndRejoinsTheTree() {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        let backgrounded = WindowID(201)
        let visible = WindowID(202)
        _ = Self.installTwoWindowTree(on: coordinator)
        desktop.setOnScreen(false, for: backgrounded)
        desktop.setSpaces([SpaceID(1)], for: backgrounded)
        desktop.setLiveWindowUnavailable(true, for: backgrounded)

        #expect(coordinator.requestReconcile() == .ran)
        #expect(!coordinator.tree.contains(windowID: backgrounded), "an unresolved off-screen window must not reserve a leaf")
        #expect(desktop.window(visible)?.frame == Self.screen, "the remaining window must fill the released space")
        #expect(!log.diagnostics.contains { $0.level == .fault }, "a background window still assigned to the Space is not an invariant break")

        desktop.setOnScreen(true, for: backgrounded)
        desktop.setLiveWindowUnavailable(false, for: backgrounded)
        #expect(coordinator.requestReconcile() == .ran)
        #expect(coordinator.tree.contains(windowID: backgrounded), "the window must rejoin when it becomes addressable again")
    }

    @Test("an off-screen window with an unreadable frame releases its current-Space slot")
    @MainActor
    func unreadableOffScreenCurrentSpaceWindowReleasesAndRejoinsTheTree() {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        let backgrounded = WindowID(201)
        let visible = WindowID(202)
        _ = Self.installTwoWindowTree(on: coordinator)
        desktop.setOnScreen(false, for: backgrounded)
        desktop.setSpaces([SpaceID(1)], for: backgrounded)
        desktop.makeFrameUnreadable(backgrounded)

        #expect(coordinator.requestReconcile() == .ran)
        #expect(!coordinator.tree.contains(windowID: backgrounded), "an unreadable off-screen frame must not reserve a leaf")
        #expect(desktop.window(visible)?.frame == Self.screen, "the remaining window must fill the released space")
        #expect(!log.diagnostics.contains { $0.level == .fault }, "an unreadable background window is not an invariant break")

        desktop.setOnScreen(true, for: backgrounded)
        desktop.makeFrameReadable(backgrounded)
        #expect(coordinator.requestReconcile() == .ran)
        #expect(coordinator.tree.contains(windowID: backgrounded), "the window must rejoin once its frame is readable again")
    }

    @Test("paused tiling returns disabled without reads, writes, or a queued debt")
    @MainActor
    func pausedReturnsDisabled() {
        let (coordinator, desktop, _, log) = Self.makeCoordinator()
        let a = WindowID(201)
        let installed = Self.installTwoWindowTree(on: coordinator)
        let expected = Self.expectedFrame(installed.leafA, in: installed.tree)
        // 装配阶段可能已经留下与本请求无关的欠账；连续排到干净，才能单独证明 disabled 不新增欠账。
        coordinator.scheduler.flushIfNeeded()
        coordinator.scheduler.flushIfNeeded()
        coordinator.toggleEnabled()

        desktop.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )
        let readsBefore = log.reads.count
        let writesBefore = log.writes.count

        #expect(coordinator.requestReconcile() == .disabled)
        #expect(log.reads.count == readsBefore)
        #expect(log.writes.count == writesBefore)
        #expect(desktop.window(a)?.frame != expected)
    }

    @Test("a window fact arriving during manual reconcile stays queued for the next tick")
    @MainActor
    func factArrivingDuringReconcileSurvives() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let backing = FakeWindowWriter(log: log, desktop: desktop)
        let writer = TriggeringWriter(backing: backing)
        let observer = FakeObserver()
        desktop.setDisplays([SharedFixtures.display(id: "main", Self.screen)])
        desktop.insert(Self.window(WindowID(201)))
        desktop.insert(Self.window(WindowID(202)))

        let coordinator = TilingCoordinator(
            config: Self.config,
            desktop: desktop,
            writer: writer,
            diagnostics: FakeDiagnostics(log: log),
            observer: observer
        )
        let installed = Self.installTwoWindowTree(on: coordinator)
        let expected = Self.expectedFrame(installed.leafA, in: installed.tree)
        desktop.moveExternally(
            WindowID(201),
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )

        writer.onNextPlace = {
            observer.onChange?(.moved(WindowID(201)))
        }
        #expect(coordinator.requestReconcile() == .ran)
        writer.onNextPlace = nil

        let readsAfterManualPass = log.reads.count
        coordinator.scheduler.flushIfNeeded()
        #expect(
            log.reads.count > readsAfterManualPass,
            "the fact delivered inside the pass must remain dirty for the following tick"
        )
    }

    @Test("an event before manual reconcile leads to one correction, not a duplicate refresh")
    @MainActor
    func eventBeforeRequestDoesNotDuplicate() {
        let (coordinator, desktop, observer, log) = Self.makeCoordinator()
        let a = WindowID(201)
        let installed = Self.installTwoWindowTree(on: coordinator)
        let expected = Self.expectedFrame(installed.leafA, in: installed.tree)
        desktop.moveExternally(
            a,
            to: Rect(x: expected.x + 100, y: expected.y, width: expected.width, height: expected.height)
        )
        observer.onChange?(.moved(a))

        let writesBefore = log.writes.filter { $0.kind == .place && $0.windowID == a }.count
        #expect(coordinator.requestReconcile() == .ran)
        let places = log.writes.filter { $0.kind == .place && $0.windowID == a }.count
        #expect(places == writesBefore + 1)
        #expect(desktop.window(a)?.frame == expected)

        coordinator.scheduler.flushIfNeeded()
        #expect(log.writes.filter { $0.kind == .place && $0.windowID == a }.count == places)
    }
}

/// 在第一次真实布局写入时同步投递一条窗口事实，用来复现“执行期间又来了新事实”。
private final class TriggeringWriter: WindowWriting, @unchecked Sendable {

    var onNextPlace: (() -> Void)?

    private let backing: FakeWindowWriter

    init(backing: FakeWindowWriter) {
        self.backing = backing
    }

    func place(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws {
        let callback = onNextPlace
        onNextPlace = nil
        callback?()
        try backing.place(windowID, at: frame, clamping: clamping)
    }

    func park(_ windowID: WindowID, at frame: Rect) throws {
        try backing.park(windowID, at: frame)
    }

    func raise(_ windowID: WindowID) throws {
        try backing.raise(windowID)
    }

    func activate(_ windowID: WindowID) throws {
        try backing.activate(windowID)
    }

    func minimize(_ windowID: WindowID) throws {
        try backing.minimize(windowID)
    }
}
