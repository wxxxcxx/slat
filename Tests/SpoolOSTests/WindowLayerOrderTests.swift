import Testing
import Foundation
import CoreGraphics
@testable import SpoolOS
@testable import SpoolCore

/// 真实拖动只通过 `DesktopReading` 获取窗口层序；这组测试不启动 WindowServer。
@Suite("Window layer order under the pointer")
@MainActor
struct WindowLayerOrderTests {

    @Test("the engine never calls WindowServer's layer API directly")
    func engineOnlyReadsLayerOrderThroughDesktopReading() throws {
        let sourceRoot = Self.repositoryRoot.appending(path: "Sources/SpoolCore")
        let files = try #require(
            FileManager.default.enumerator(
                at: sourceRoot,
                includingPropertiesForKeys: nil
            )?.allObjects as? [URL]
        )
        let offenders = try files
            .filter { $0.pathExtension == "swift" }
            .filter { url in
                try String(contentsOf: url, encoding: .utf8).contains("CGWindowListCopyWindowInfo")
            }
            .map(\.lastPathComponent)

        #expect(
            offenders.isEmpty,
            "engine sources must use DesktopReading; direct WindowServer calls found in \(offenders)"
        )
    }

    @Test("the coordinator picks the second layer when the top layer is not in the tree")
    func coordinatorSkipsNonTreeTopLayer() {
        let (order, log, sourcePoint) = Self.dragAndDrop(
            windowOrder: [WindowID(900), WindowID(102), WindowID(101)]
        )

        #expect(order == [WindowID(101), WindowID(103), WindowID(102)])
        #expect(
            log.reads.contains { read in
                guard case .windowIDs(let readPoint) = read.kind else { return false }
                return readPoint == sourcePoint
            },
            "the coordinator must ask the injected DesktopReading for the layer order"
        )
    }

    @Test("Spool surfaces, floats, and unrelated windows lose to the first tree member")
    func membershipFilterExcludesSpoolSurfacesAndUnrelatedWindows() {
        let (order, _, _) = Self.dragAndDrop(
            windowOrder: [
                WindowID(9_001), // Spool overlay
                WindowID(9_002), // Spool stand-in
                WindowID(202),   // floating window
                WindowID(303),   // unrelated application window
                WindowID(101),
                WindowID(102),
            ],
            floating: [WindowID(202)]
        )

        #expect(order == [WindowID(103), WindowID(102), WindowID(101)])
    }

    @Test("layer order decides between multiple windows that belong to the tree")
    func layerOrderDecidesBetweenMultipleTreeMembers() {
        let (order, _, _) = Self.dragAndDrop(
            windowOrder: [WindowID(303), WindowID(102), WindowID(101)]
        )

        #expect(order == [WindowID(101), WindowID(103), WindowID(102)])
    }

    @Test("window enumeration and pointer order share kCGWindowBounds conversion")
    func enumerationAndPointerOrderShareBoundsConversion() throws {
        let entry = Self.windowListEntry(
            id: 404,
            bounds: CGRect(x: 100, y: 120, width: 300, height: 200)
        )

        let window = try #require(WindowEnumerator.makeWindow(from: entry))
        #expect(window.cgBounds == Rect(x: 100, y: 120, width: 300, height: 200))
        #expect(
            WindowEnumerator.windowIDs(at: Point(x: 250, y: 220), from: [entry]) == [WindowID(404)],
            "the pointer path must consume the same converted Rect and keep the list's front-to-back order"
        )
        #expect(WindowEnumerator.windowIDs(at: Point(x: 401, y: 321), from: [entry]).isEmpty)
    }

    @Test("FakeDesktop returns the preset layer order")
    func fakeDesktopReturnsPresetOrder() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        desktop.setWindowOrder([WindowID(303), WindowID(101), WindowID(202)])

        #expect(
            desktop.windowIDs(at: Point(x: 240, y: 320))
                == [WindowID(303), WindowID(101), WindowID(202)]
        )
        #expect(
            log.reads.contains { read in
                guard case .windowIDs(let point) = read.kind else { return false }
                return point == Point(x: 240, y: 320)
            },
            "the fake must expose this through DesktopReading, not an engine-only side channel"
        )
    }

    private static var repositoryRoot: URL {
        var url = URL(filePath: #filePath)
        url.deleteLastPathComponent() // WindowLayerOrderTests.swift
        url.deleteLastPathComponent() // SpoolOSTests
        url.deleteLastPathComponent() // Tests
        return url
    }

    private static func dragAndDrop(
        windowOrder: [WindowID],
        floating: [WindowID] = []
    ) -> (order: [WindowID], log: OrderedEventLog, sourcePoint: Point) {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        desktop.setWindowOrder(windowOrder)
        desktop.setDisplays([SharedFixtures.display(id: "main", SharedFixtures.screen)])
        let events = SystemEventSources()
        let coordinator = TilingCoordinator(
            config: .default,
            desktop: desktop,
            writer: FakeWindowWriter(log: log, desktop: desktop),
            diagnostics: FakeDiagnostics(log: log),
            standIns: nil,
            capture: SystemCapture(),
            observer: nil,
            eventSource: events,
            proxyEventSource: nil
        )
        let tree = ContainerTree(config: .default)
        tree.insertDwindle(windowIDs: [101, 102, 103], in: SharedFixtures.screen)
        coordinator.tree = tree
        for windowID in floating {
            coordinator.floatingLayer.add(windowID)
        }

        let target = tree.allLeaves().first { $0.windowID == WindowID(103) }!
        let targetRect = tree.computeLayout(in: SharedFixtures.screen)[target.node.id]!
        let sourcePoint = Point(x: 10, y: 10)
        let dropPoint = Point(x: targetRect.midX, y: targetRect.midY)

        desktop.setPointerLocation(sourcePoint)
        events.onGesture?(.mouseDown(modifiers: [.command, .option]))
        desktop.setPointerLocation(dropPoint)
        events.onGesture?(.mouseUp)

        return (tree.allLeaves().map(\.windowID), log, sourcePoint)
    }

    private static func windowListEntry(id: UInt32, bounds: CGRect) -> [CFString: Any] {
        [
            kCGWindowNumber: NSNumber(value: id),
            kCGWindowOwnerPID: NSNumber(value: 999),
            kCGWindowOwnerName: "Synthetic",
            kCGWindowLayer: NSNumber(value: 0),
            kCGWindowAlpha: NSNumber(value: 1.0),
            kCGWindowIsOnscreen: NSNumber(value: true),
            kCGWindowSharingState: NSNumber(value: 1),
            kCGWindowBounds: [
                "X": NSNumber(value: Double(bounds.origin.x)),
                "Y": NSNumber(value: Double(bounds.origin.y)),
                "Width": NSNumber(value: Double(bounds.size.width)),
                "Height": NSNumber(value: Double(bounds.size.height))
            ] as NSDictionary
        ]
    }
}
