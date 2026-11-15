import AppKit
import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

@Suite("Split handle windows")
struct SplitHandleWindowBehaviorTests {

    @Test("the visible pill is also the whole interactive window")
    @MainActor
    func windowFrameEqualsVisiblePill() {
        let window = SplitHandleOverlay(
            splitNodeID: UUID(),
            leftChildIndex: 0,
            orientation: .horizontal
        )
        let geometry = SharedFixtures.geometry()
        let bounds = Rect(x: 498, y: 376, width: 4, height: 48)

        window.update(handleBounds: bounds, geometry: geometry)

        let expected = geometry.appKitRect(for: bounds)
        #expect(abs(window.frame.minX - expected.minX) < 0.001)
        #expect(abs(window.frame.minY - expected.minY) < 0.001)
        #expect(abs(window.frame.width - expected.width) < 0.001)
        #expect(abs(window.frame.height - expected.height) < 0.001)
        #expect(window.currentPillAlpha == SplitHandleMetrics.idleAlpha)
        #expect(window.contentView?.bounds.size == expected.size.cgSize)
    }

    @Test("a handle belongs to one Space and cannot be managed into Mission Control")
    @MainActor
    func handleBelongsToOneSpace() {
        let window = SplitHandleOverlay(
            splitNodeID: UUID(),
            leftChildIndex: 0,
            orientation: .vertical
        )

        #expect(!window.collectionBehavior.contains(.canJoinAllSpaces))
        #expect(window.collectionBehavior.contains(.transient))
        #expect(!window.collectionBehavior.contains(.managed))
    }

    @Test("hover selects the resize cursor for the split orientation")
    @MainActor
    func cursorMatchesOrientation() {
        #expect(SplitHandleOverlay.resizeCursor(for: .horizontal) === NSCursor.resizeLeftRight)
        #expect(SplitHandleOverlay.resizeCursor(for: .vertical) === NSCursor.resizeUpDown)
    }

    @Test("the pill owns the cursor rect and accepts the first mouse")
    @MainActor
    func pillAcceptsFirstMouseWithResizeCursor() {
        let window = SplitHandleOverlay(
            splitNodeID: UUID(),
            leftChildIndex: 0,
            orientation: .horizontal
        )

        #expect(window.acceptsFirstMouseForHandle)
        #expect(window.handleCursor === NSCursor.resizeLeftRight)
        #expect(window.styleMask.contains(.nonactivatingPanel))
    }

    @Test("a handle reports drag start and end exactly once")
    @MainActor
    func handleReportsDragBoundaries() throws {
        let window = SplitHandleOverlay(
            splitNodeID: UUID(),
            leftChildIndex: 0,
            orientation: .horizontal
        )
        var states: [Bool] = []
        var ended = 0
        window.onDragStateChange = { states.append($0) }
        window.onDragEnded = { ended += 1 }
        let down = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            eventNumber: 0,
            clickCount: 1,
            pressure: 1
        ))
        let up = try #require(NSEvent.mouseEvent(
            with: .leftMouseUp,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            eventNumber: 1,
            clickCount: 1,
            pressure: 0
        ))

        window.mouseDown(with: down)
        window.mouseUp(with: up)

        #expect(states == [true, false])
        #expect(ended == 1)
    }

    @Test("hover pushes and exit pops the resize cursor")
    @MainActor
    func hoverPushesAndPopsCursor() throws {
        let window = SplitHandleOverlay(
            splitNodeID: UUID(),
            leftChildIndex: 0,
            orientation: .horizontal
        )
        let entered = try #require(NSEvent.mouseEvent(
            with: .mouseMoved,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            eventNumber: 0,
            clickCount: 0,
            pressure: 0
        ))
        let exited = try #require(NSEvent.mouseEvent(
            with: .mouseMoved,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            eventNumber: 1,
            clickCount: 0,
            pressure: 0
        ))
        let cursor = CursorControllerSpy()
        window.cursorController = cursor

        window.mouseEntered(with: entered)
        #expect(window.isCursorPushed)
        #expect(cursor.pushCount == 1)
        window.mouseExited(with: exited)
        #expect(!window.isCursorPushed)
        #expect(cursor.popCount == 1)
    }

    @Test("a reused handle follows a split orientation change")
    @MainActor
    func reusedHandleUpdatesOrientation() {
        let window = SplitHandleOverlay(
            splitNodeID: UUID(),
            leftChildIndex: 0,
            orientation: .horizontal
        )

        window.updateOrientation(.vertical)

        #expect(window.orientation == .vertical)
    }

    @Test("three siblings get one handle for each adjacent boundary")
    @MainActor
    func threeSiblingsGetTwoHandles() {
        let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 12)
        let tree = ContainerTree(config: config)
        let leaves = [
            ContainerNode.leaf(windowID: WindowID(8_000_001)),
            ContainerNode.leaf(windowID: WindowID(8_000_002)),
            ContainerNode.leaf(windowID: WindowID(8_000_003)),
        ]
        let root = ContainerNode.split(orientation: .horizontal, children: leaves)
        tree.setRoot(root)
        let handles = SplitHandles()

        handles.update(
            spaces: [
                SplitHandleSpaceLayout(
                    spaceID: SpaceLifecycleFixture.spaceA,
                    root: root,
                    layouts: tree.computeLayout(in: SharedFixtures.screen),
                    geometry: SharedFixtures.geometry()
                ),
            ],
            config: config
        )

        #expect(handles.handleCount == 2)
        #expect(handles.visibleHandleCount == 2)
    }

    @Test("invisible Space handles are hidden, retained and reused")
    @MainActor
    func invisibleSpaceHandlesAreReused() {
        let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 12)
        let twoLeaves = ContainerNode.split(orientation: .horizontal, children: [
            ContainerNode.leaf(windowID: WindowID(8_000_011)),
            ContainerNode.leaf(windowID: WindowID(8_000_012)),
        ])
        let threeLeaves = ContainerNode.split(orientation: .horizontal, children: [
            ContainerNode.leaf(windowID: WindowID(8_000_021)),
            ContainerNode.leaf(windowID: WindowID(8_000_022)),
            ContainerNode.leaf(windowID: WindowID(8_000_023)),
        ])
        var created = 0
        let handles = SplitHandles { splitNodeID, leftChildIndex, orientation in
            created += 1
            return SplitHandleOverlay(
                splitNodeID: splitNodeID,
                leftChildIndex: leftChildIndex,
                orientation: orientation
            )
        }

        handles.update(
            spaces: [Self.layout(space: SpaceLifecycleFixture.spaceA, root: twoLeaves, config: config)],
            config: config
        )
        #expect(handles.visibleHandleCount == 1)

        handles.update(
            spaces: [Self.layout(space: SpaceLifecycleFixture.spaceB, root: threeLeaves, config: config)],
            config: config
        )
        #expect(handles.handleCount == 3)
        #expect(handles.visibleHandleCount == 2)

        handles.update(
            spaces: [Self.layout(space: SpaceLifecycleFixture.spaceA, root: twoLeaves, config: config)],
            config: config
        )

        #expect(created == 3)
        #expect(handles.handleCount == 3)
        #expect(handles.visibleHandleCount == 1)
    }

    @Test("clearing a visible Space's tree disposes only that Space's handles")
    @MainActor
    func clearedTreeDisposesHandles() {
        let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 12)
        let root = ContainerNode.split(orientation: .horizontal, children: [
            ContainerNode.leaf(windowID: WindowID(8_000_031)),
            ContainerNode.leaf(windowID: WindowID(8_000_032)),
        ])
        let handles = SplitHandles()

        handles.update(
            spaces: [
                Self.layout(space: SpaceLifecycleFixture.spaceA, root: root, config: config),
                Self.layout(space: SpaceLifecycleFixture.spaceB, root: root, config: config),
            ],
            config: config
        )
        #expect(handles.visibleHandleCount == 2)

        handles.update(
            spaces: [
                SplitHandleSpaceLayout(
                    spaceID: SpaceLifecycleFixture.spaceA,
                    root: nil,
                    layouts: [:],
                    geometry: SharedFixtures.geometry()
                ),
                Self.layout(space: SpaceLifecycleFixture.spaceB, root: root, config: config),
            ],
            config: config
        )

        #expect(handles.handleCount == 1)
        #expect(handles.visibleHandleCount == 1)
    }

    private static func layout(space: SpaceID, root: ContainerNode, config: LayoutConfig) -> SplitHandleSpaceLayout {
        let tree = ContainerTree(config: config)
        tree.setRoot(root)
        return SplitHandleSpaceLayout(
            spaceID: space,
            root: root,
            layouts: tree.computeLayout(in: SharedFixtures.screen),
            geometry: SharedFixtures.geometry()
        )
    }
}

private final class CursorControllerSpy: SplitHandleCursorControlling {
    private(set) var pushCount = 0
    private(set) var popCount = 0
    private(set) var setCount = 0

    func push(_ cursor: NSCursor) { pushCount += 1 }
    func pop() { popCount += 1 }
    func set(_ cursor: NSCursor) { setCount += 1 }
}
