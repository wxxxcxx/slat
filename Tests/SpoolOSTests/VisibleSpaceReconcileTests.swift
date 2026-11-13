import Testing
import Foundation
import SpoolOS
import SpoolSettings
@testable import SpoolCore

/// Visible Full Reconcile across the set of Spaces currently shown by the displays.
///
/// The desktop port is the fact boundary; these tests observe resolved Visible Spaces, tree membership,
/// scheduler flushing, and real-window writes through the injected `DesktopReading` / `WindowWriting` ports.
@Suite("Visible Space full reconciliation")
struct VisibleSpaceReconcileTests {
    private static let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 0)
    private static let screen = Rect(x: 0, y: 0, width: 1_000, height: 800)
    private static let spaceA = SpaceID(1)
    private static let spaceB = SpaceID(2)

    private static func display(
        id: String,
        space: SpaceID,
        active: Bool = false,
        frame: Rect = screen
    ) -> DisplayInfo {
        DisplayInfo(
            id: DisplayID(id),
            frame: frame,
            visibleFrame: frame,
            menuBarHeight: 0,
            spaces: [space],
            currentSpace: space,
            name: id,
            isActive: active
        )
    }

    private static func window(_ id: WindowID, space: SpaceID, onScreen: Bool = true) -> LiveWindow {
        let facts = Window(
            id: id,
            pid: ProcessID(77),
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: onScreen,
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
    private static func makeCoordinatorWithTwoVisibleSpaces(
        windows: [(window: LiveWindow, space: SpaceID)]
    ) -> (TilingCoordinator, FakeDesktop, ContainerTree, SystemEventSources, OrderedEventLog) {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        desktop.setDisplays([
            display(id: "main", space: spaceA, active: true),
            display(id: "side", space: spaceB),
        ])
        for entry in windows {
            desktop.insert(entry.window)
            desktop.setSpaces([entry.space], for: entry.window.id)
        }

        let events = SystemEventSources()
        let coordinator = TilingCoordinator(
            config: config,
            desktop: desktop,
            writer: writer,
            diagnostics: FakeDiagnostics(log: log),
            standIns: nil,
            capture: FakeCapture(log: log),
            observer: nil,
            eventSource: events,
            proxyEventSource: nil
        )

        // Visit Space B once so it is a Known Space, then return to A with both displays visible.
        desktop.setDisplays([
            display(id: "main", space: spaceA),
            display(id: "side", space: spaceB, active: true),
        ])
        coordinator.handleSpaceChanged()
        let treeB = ContainerTree(config: config)
        treeB.insertDwindle(
            windowIDs: windows.filter { $0.space == spaceB }.map(\.window.id),
            in: screen
        )
        coordinator.tree = treeB

        desktop.setDisplays([
            display(id: "main", space: spaceA, active: true),
            display(id: "side", space: spaceB),
        ])
        coordinator.handleSpaceChanged()
        return (coordinator, desktop, treeB, events, log)
    }

    @Test("Visible Spaces are the set of each display's current Space")
    func visibleSpacesComeFromEveryDisplay() {
        let visible = VisibleSpaceSet(displays: [
            Self.display(id: "main", space: Self.spaceA, active: true),
            Self.display(id: "side", space: Self.spaceB),
            Self.display(id: "mirror", space: Self.spaceA),
        ])

        #expect(visible.spaceIDs == [Self.spaceA, Self.spaceB])
        #expect(visible.contains(Self.spaceB))
    }

    @Test("a newly Visible but not-yet-Known Space is adopted and laid out")
    @MainActor
    func newlyVisibleUnknownSpaceIsCreatedAndLaidOut() {
        let a = WindowID(161)
        let b = WindowID(261)
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        desktop.setDisplays([Self.display(id: "main", space: Self.spaceA, active: true)])
        for (window, space) in [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(b, space: Self.spaceB), Self.spaceB),
        ] {
            desktop.insert(window)
            desktop.setSpaces([space], for: window.id)
        }
        let coordinator = TilingCoordinator(
            config: Self.config,
            desktop: desktop,
            writer: writer,
            diagnostics: FakeDiagnostics(log: log)
        )

        desktop.setDisplays([
            Self.display(id: "main", space: Self.spaceA, active: true),
            Self.display(id: "side", space: Self.spaceB),
        ])
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()

        #expect(desktop.window(b)?.frame == Self.screen)
        #expect(log.writes.contains { $0.windowID == b })
    }

    @Test("retiling the active Space does not pull in windows from another Visible Space")
    @MainActor
    func retileIsScopedToItsSpace() {
        let a = WindowID(151)
        let b = WindowID(251)
        let (coordinator, _, _, _, _) = Self.makeCoordinatorWithTwoVisibleSpaces(windows: [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(b, space: Self.spaceB), Self.spaceB),
        ])

        coordinator.retileAll()

        #expect(coordinator.tree.allWindowIDs == [a])
    }

    @Test("switching to a Known Space restores its layout once through the shared Dirty Mark")
    @MainActor
    func spaceSwitchRestoresKnownTreeOnce() {
        let a = WindowID(141)
        let b = WindowID(241)
        let (coordinator, desktop, _, events, log) = Self.makeCoordinatorWithTwoVisibleSpaces(windows: [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(b, space: Self.spaceB), Self.spaceB),
        ])
        desktop.moveExternally(b, to: Rect(x: 190, y: 120, width: 360, height: 240))
        let writesBefore = log.writes.count
        let readsBefore = log.reads.count

        desktop.setDisplays([Self.display(id: "main", space: Self.spaceB, active: true)])
        events.onGesture?(.spaceChanged)
        coordinator.scheduler.flushIfNeeded()

        #expect(desktop.window(b)?.frame == Self.screen)
        #expect(log.writes.dropFirst(writesBefore).filter { $0.windowID == b }.count == 1)
        #expect(log.reads.dropFirst(readsBefore).filter { $0.kind == .windows }.count == 1)
    }

    @Test("a newly Visible Space is fully laid out without a session window-set change")
    @MainActor
    func newlyVisibleSpaceForcesOneFullLayout() {
        let a = WindowID(131)
        let b = WindowID(231)
        let (coordinator, desktop, _, _, log) = Self.makeCoordinatorWithTwoVisibleSpaces(windows: [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(b, space: Self.spaceB), Self.spaceB),
        ])

        desktop.setDisplays([Self.display(id: "main", space: Self.spaceA, active: true)])
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()

        let displaced = Rect(x: 140, y: 90, width: 420, height: 260)
        desktop.moveExternally(b, to: displaced)
        let writesBefore = log.writes.count
        let readsBefore = log.reads.count

        // The Space switch event is the fast hint; the session-wide window set is unchanged.
        desktop.setDisplays([
            Self.display(id: "main", space: Self.spaceA, active: true),
            Self.display(id: "side", space: Self.spaceB),
        ])
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()

        #expect(desktop.window(b)?.frame == Self.screen)
        #expect(log.writes.dropFirst(writesBefore).filter { $0.windowID == b }.count == 1)
        #expect(log.reads.dropFirst(readsBefore).filter { $0.kind == .windows }.count == 1)
    }

    @Test("Visible Space membership changes preserve tree identity, slots, and ratios")
    @MainActor
    func visibleMembershipChangePreservesTreeShape() throws {
        let a = WindowID(181)
        let b1 = WindowID(281)
        let b2 = WindowID(282)
        let b3 = WindowID(283)
        let (coordinator, desktop, treeB, _, _) = Self.makeCoordinatorWithTwoVisibleSpaces(windows: [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(b1, space: Self.spaceB), Self.spaceB),
            (Self.window(b2, space: Self.spaceB), Self.spaceB),
            (Self.window(b3, space: Self.spaceB), Self.spaceB),
        ])
        let left = ContainerNode.leaf(windowID: b1)
        let middle = ContainerNode.leaf(windowID: b2)
        let right = ContainerNode.leaf(windowID: b3)
        let rootID = UUID()
        treeB.setRoot(
            ContainerNode.split(
                orientation: .horizontal,
                children: [left, middle, right],
                ratios: [0.2, 0.3, 0.5],
                id: rootID
            )
        )

        desktop.close(b2)
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()

        let root = try #require(treeB.root)
        #expect(root.id == rootID)
        #expect(root.children.map(\.id) == [left.id, right.id])
        let ratios = root.ratios
        #expect(abs(ratios[0] - 2.0 / 7.0) < 0.000_000_000_001)
        #expect(abs(ratios[1] - 5.0 / 7.0) < 0.000_000_000_001)
    }

    @Test("every unmanageable state releases a slot in a non-active Visible Space")
    @MainActor
    func unmanageableWindowsInVisibleSpaceReleaseTheirSlots() {
        let a = WindowID(171)
        let survivor = WindowID(271)
        let hidden = WindowID(272)
        let minimized = WindowID(273)
        let unresolved = WindowID(274)
        let background = WindowID(275)
        let (coordinator, desktop, treeB, _, _) = Self.makeCoordinatorWithTwoVisibleSpaces(windows: [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(survivor, space: Self.spaceB), Self.spaceB),
            (Self.window(hidden, space: Self.spaceB), Self.spaceB),
            (Self.window(minimized, space: Self.spaceB), Self.spaceB),
            (Self.window(unresolved, space: Self.spaceB), Self.spaceB),
            (Self.window(background, space: Self.spaceB, onScreen: false), Self.spaceB),
        ])
        desktop.setHidden(true, for: hidden)
        desktop.setMinimized(true, for: minimized)
        desktop.setLiveWindowUnavailable(true, for: unresolved)

        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()

        #expect(treeB.allWindowIDs == [survivor])
        #expect(desktop.window(survivor)?.frame == Self.screen)
    }

    @Test("an invisible Space gets in-memory membership changes but zero live reads or writes")
    @MainActor
    func invisibleSpaceNeverReadsLiveOrWritesWindows() {
        let a = WindowID(121)
        let b1 = WindowID(221)
        let b2 = WindowID(222)
        let (coordinator, desktop, treeB, _, log) = Self.makeCoordinatorWithTwoVisibleSpaces(windows: [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(b1, space: Self.spaceB), Self.spaceB),
            (Self.window(b2, space: Self.spaceB), Self.spaceB),
        ])

        desktop.setDisplays([Self.display(id: "main", space: Self.spaceA, active: true)])
        desktop.close(b2)
        let writesBefore = log.writes.count
        let readsBefore = log.reads.count

        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()

        #expect(!treeB.contains(windowID: b2))
        let newWrites = log.writes.dropFirst(writesBefore)
        #expect(
            !newWrites.contains { $0.windowID == b1 || $0.windowID == b2 },
            "invisible Space windows must never receive real writes"
        )
        let newReads = log.reads.dropFirst(readsBefore)
        #expect(!newReads.contains { $0.kind == .window(b1) })
        #expect(!newReads.contains { $0.kind == .window(b2) })
    }

    @Test("hiding a window in a non-active Visible Space releases its slot and reflows")
    @MainActor
    func hiddenWindowInVisibleSpaceIsFullyReconciled() {
        let a = WindowID(111)
        let b1 = WindowID(211)
        let b2 = WindowID(212)
        let (coordinator, desktop, treeB, _, _) = Self.makeCoordinatorWithTwoVisibleSpaces(windows: [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(b1, space: Self.spaceB), Self.spaceB),
            (Self.window(b2, space: Self.spaceB), Self.spaceB),
        ])
        desktop.setHidden(true, for: b2)

        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()

        #expect(!treeB.contains(windowID: b2))
        #expect(treeB.allWindowIDs == [b1])
        #expect(desktop.window(b1)?.frame == Self.screen)
    }

    @Test("closing a window on a second Visible Space reflows its remaining sibling")
    @MainActor
    func visibleWindowCloseReflowsOnEveryVisibleSpace() {
        let a = WindowID(101)
        let b1 = WindowID(201)
        let b2 = WindowID(202)
        let (coordinator, desktop, treeB, _, log) = Self.makeCoordinatorWithTwoVisibleSpaces(windows: [
            (Self.window(a, space: Self.spaceA), Self.spaceA),
            (Self.window(b1, space: Self.spaceB), Self.spaceB),
            (Self.window(b2, space: Self.spaceB), Self.spaceB),
        ])

        // Give B a two-window layout, then remove one through the full membership pass.
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()
        desktop.close(b2)
        let writesBefore = log.writes.count

        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()

        #expect(!treeB.contains(windowID: b2))
        #expect(treeB.allWindowIDs == [b1])
        #expect(desktop.window(b1)?.frame == Self.screen)
        #expect(log.writes.dropFirst(writesBefore).contains { $0.windowID == b1 })
    }
}
