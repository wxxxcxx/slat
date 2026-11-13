import Testing
import Foundation
import SpoolOS
import SpoolSettings
@testable import SpoolCore

/// Global membership reconciliation across every Known Space.
///
/// The coordinator remains the production seam. These tests exercise the same injectable
/// `DesktopReading` / `WindowWriting` ports one level closer to tree membership so two Known Spaces can
/// be observed without also requiring ticket 03's visible-Space layout loop.
@Suite("Global membership reconciliation")
struct GlobalMembershipReconcileTests {
    private static let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 0)
    private static let screen = Rect(x: 0, y: 0, width: 1_000, height: 800)
    private static let spaceA = SpaceID(1)
    private static let spaceB = SpaceID(2)

    private static func window(_ id: WindowID, onScreen: Bool) -> LiveWindow {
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
    private static func makeModel() -> (WindowModel, FakeDesktop, OrderedEventLog) {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        desktop.setDisplays([SharedFixtures.display(id: "main", screen)])
        let model = WindowModel(config: config, desktop: desktop, writer: writer)
        return (model, desktop, log)
    }

    @MainActor
    private static func makeModelWithVisuals() -> (
        WindowModel,
        FakeDesktop,
        FakeStandInPresenter,
        OrderedEventLog
    ) {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let capture = FakeCapture(log: log)
        desktop.setDisplays([SharedFixtures.display(id: "main", screen)])
        let model = WindowModel(
            config: config,
            desktop: desktop,
            writer: writer,
            standIns: presenter,
            capture: capture
        )
        return (model, desktop, presenter, log)
    }

    @MainActor
    private static func installWindowInSecondKnownSpace(
        _ windowID: WindowID,
        onScreen: Bool,
        model: WindowModel,
        desktop: FakeDesktop
    ) -> ContainerTree {
        desktop.insert(Self.window(windowID, onScreen: onScreen))
        desktop.setSpaces([spaceB], for: windowID)
        model.spaces.switchTo(spaceID: spaceB, config: config)
        let tree = model.spaces.currentTree
        tree.insert(windowID: windowID, in: Self.screen)
        model.spaces.switchTo(spaceID: spaceA, config: config)
        return model.spaces.tree(forSpace: spaceB)!
    }

    @MainActor
    private static func ensureKnownSpace(
        _ spaceID: SpaceID,
        model: WindowModel
    ) -> ContainerTree {
        model.spaces.ensureTree(forSpace: spaceID, config: config)
    }

    @Test("migration keeps the classification cache until the window leaves every tree")
    @MainActor
    func migrationKeepsClassificationCache() throws {
        let (model, desktop, _) = Self.makeModel()
        let id = WindowID(4203)
        let sourceTree = model.spaces.currentTree
        let targetTree = Self.ensureKnownSpace(Self.spaceB, model: model)

        desktop.insert(Self.window(id, onScreen: false))
        desktop.setSpaces([Self.spaceA], for: id)
        sourceTree.insert(windowID: id, in: Self.screen)
        model.managed.recordTiled(id, liveWindow: Self.window(id, onScreen: false))
        model.spaces.switchTo(spaceID: Self.spaceA, config: Self.config)

        desktop.setSpaces([Self.spaceB], for: id)
        _ = model.reconcileMembership()

        #expect(targetTree.contains(windowID: id))
        #expect(model.managed.classCache[id] == .tiled)
    }

    @Test("a window migrating between two Known Spaces updates both trees")
    @MainActor
    func migrationBetweenKnownSpacesUpdatesBothTrees() throws {
        let (model, desktop, log) = Self.makeModel()
        let id = WindowID(4202)
        let source = Self.spaceA
        let target = Self.spaceB
        let sourceTree = Self.ensureKnownSpace(source, model: model)
        let targetTree = Self.ensureKnownSpace(target, model: model)

        desktop.insert(Self.window(id, onScreen: false))
        desktop.setSpaces([source], for: id)
        sourceTree.insert(windowID: id, in: Self.screen)
        model.spaces.switchTo(spaceID: SpaceID(1), config: Self.config)

        desktop.setSpaces([target], for: id)
        _ = model.reconcileMembership()

        #expect(!sourceTree.contains(windowID: id))
        #expect(targetTree.contains(windowID: id))
        #expect(log.writes.isEmpty, "invisible Space reconciliation must not write real windows")
        #expect(
            log.reads.filter { $0.kind == .windows }.count == 1,
            "one reconciliation snapshots the session-wide window set exactly once"
        )
        #expect(
            !log.reads.contains { $0.kind == .window(id) },
            "migration between inactive Known Spaces needs ownership metadata, not AX liveness"
        )
    }

    @Test("migration preserves the source tree's surviving slots, ratios, and node identities")
    @MainActor
    func migrationPreservesSourceTreeShape() throws {
        let (model, desktop, log) = Self.makeModel()
        let moving = WindowID(4206)
        let left = WindowID(4207)
        let right = WindowID(4208)
        let source = SpaceID(2)
        let target = SpaceID(3)
        let sourceTree = Self.ensureKnownSpace(source, model: model)
        let targetTree = Self.ensureKnownSpace(target, model: model)
        let leftNode = ContainerNode.leaf(windowID: left)
        let movingNode = ContainerNode.leaf(windowID: moving)
        let rightNode = ContainerNode.leaf(windowID: right)
        let rootID = UUID()
        sourceTree.setRoot(
            ContainerNode.split(
                orientation: .horizontal,
                children: [leftNode, movingNode, rightNode],
                ratios: [0.2, 0.3, 0.5],
                id: rootID
            )
        )

        for id in [moving, left, right] {
            desktop.insert(Self.window(id, onScreen: false))
            desktop.setSpaces([source], for: id)
        }
        model.spaces.switchTo(spaceID: SpaceID(1), config: Self.config)
        desktop.setSpaces([target], for: moving)

        _ = model.reconcileMembership()

        #expect(sourceTree.root?.id == rootID)
        #expect(sourceTree.root?.children.map(\.id) == [leftNode.id, rightNode.id])
        let ratios = sourceTree.root?.ratios ?? []
        #expect(ratios.count == 2)
        #expect(abs(ratios[0] - 2.0 / 7.0) < 0.000_000_000_001)
        #expect(abs(ratios[1] - 5.0 / 7.0) < 0.000_000_000_001)
        #expect(targetTree.contains(windowID: moving))
        #expect(log.writes.isEmpty, "migration between invisible Known Spaces must not write windows")
        #expect(
            log.reads.allSatisfy {
                if case .window = $0.kind { return false }
                return true
            },
            "invisible migration must stay on metadata reads"
        )
    }

    @Test("an ordinary off-screen window stays in its invisible Known Space")
    @MainActor
    func offScreenWindowStaysInInvisibleKnownSpace() throws {
        let (model, desktop, log) = Self.makeModel()
        let id = WindowID(4204)
        let tree = Self.installWindowInSecondKnownSpace(
            id,
            onScreen: false,
            model: model,
            desktop: desktop
        )

        _ = model.reconcileMembership()

        #expect(tree.contains(windowID: id), "isOnScreen=false is normal for an invisible Space")
        #expect(model.managedProcesses == [ProcessID(77)], "invisible members still keep their apps observed")
        #expect(log.writes.isEmpty, "invisible Space reconciliation must not write real windows")
        #expect(
            !log.reads.contains { $0.kind == .window(id) },
            "an invisible member needs no AX liveness read while its Space ownership remains"
        )
    }

    @Test("closing an invisible window cleans every piece of managed-window state")
    @MainActor
    func closingInvisibleWindowCleansManagedState() async throws {
        let (model, desktop, presenter, log) = Self.makeModelWithVisuals()
        let id = WindowID(4205)
        let tree = Self.installWindowInSecondKnownSpace(
            id,
            onScreen: false,
            model: model,
            desktop: desktop
        )
        model.managed.recordTiled(id, liveWindow: Self.window(id, onScreen: false))
        model.managed.presentStandIn(
            for: id,
            at: Rect(x: 10, y: 10, width: 100, height: 100),
            showing: .iconOnly
        )

        // Register a real worker target and let its immediate capture finish. After membership removes the
        // window, another refresh pass must not capture it again.
        model.managed.registerSnapshot(
            windowID: id,
            targetAspectRatio: 1,
            bestCaptureSize: Size(width: 500, height: 500)
        )
        for _ in 0..<2_000 where log.captures.isEmpty {
            await Task.yield()
        }
        #expect(log.captures.contains { $0.windowID == id })

        let writesBefore = log.writes.count
        let capturesBefore = log.captures.count
        desktop.close(id)

        _ = model.reconcileMembership()
        model.managed.performSnapshotRefreshPass()
        for _ in 0..<100 {
            await Task.yield()
        }

        #expect(!tree.contains(windowID: id))
        #expect(model.managed.classCache[id] == nil, "a closed window must be forgotten")
        #expect(model.managed.proxiedWindowIDs.isEmpty, "its proxy registration must be dropped")
        #expect(presenter.presented[id] == nil, "its presented stand-in must be dismissed")
        #expect(log.standIns.contains { $0.windowID == id && $0.kind == .dismiss })
        #expect(log.captures.count == capturesBefore, "the snapshot worker must no longer target the window")
        #expect(log.writes.count == writesBefore, "invisible cleanup must not write real windows")
    }

    @Test("an invisible member leaves when its window no longer belongs to that Known Space")
    @MainActor
    func invisibleMemberLeavesAfterSpaceOwnershipDisappears() throws {
        let (model, desktop, log) = Self.makeModel()
        let id = WindowID(4201)
        let tree = Self.installWindowInSecondKnownSpace(
            id,
            onScreen: false,
            model: model,
            desktop: desktop
        )
        desktop.setSpaces([SpaceID(999)], for: id)

        _ = model.reconcileMembership()

        #expect(!tree.contains(windowID: id))
        #expect(log.writes.isEmpty, "invisible membership reconciliation must not write windows")
        #expect(
            !log.reads.contains { $0.kind == .window(id) },
            "an invisible member must be reconciled from metadata without an AX live-window read"
        )
    }
}
