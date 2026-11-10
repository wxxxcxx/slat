import Testing
import Foundation
import SpoolKit
@testable import SpoolCore
import SpoolSettings

/// 两块尺寸不同的假屏驱动布局与点击命中：断言"窗口最后落在哪、点中的是哪个容器"。
///
/// Tracing:
/// - `Sources/SpoolCore/Runtime/DisplayGeometry.swift` — 目标显示器的唯一选择规则。
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — 布局只接受调用方传入的屏幕几何。
/// - `Sources/SpoolKit/OS/DesktopReading.swift` — 显示器、Space 与指针位置都从这条 port 读。
/// - `.scratch/architecture-reset/issues/03-display-and-space-reads.md` — 测试一节。
@Suite("Display targeting and Space reads")
struct DisplaySpaceTests {

    // MARK: - Fixture

    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    private static func display(
        _ id: String,
        frame: Rect,
        visibleFrame: Rect,
        menuBarHeight: Double,
        spaces: [SpaceID],
        currentSpace: SpaceID?,
        active: Bool
    ) -> DisplayInfo {
        DisplayInfo(
            id: DisplayID(id),
            frame: frame,
            visibleFrame: visibleFrame,
            menuBarHeight: menuBarHeight,
            spaces: spaces,
            currentSpace: currentSpace,
            name: id,
            isActive: active
        )
    }

    /// 1920×1080，主屏，菜单栏 25。
    private static func firstDisplay(active: Bool) -> DisplayInfo {
        display(
            "first",
            frame: Rect(x: 0, y: 0, width: 1920, height: 1080),
            visibleFrame: Rect(x: 0, y: 25, width: 1920, height: 1030),
            menuBarHeight: 25,
            spaces: [SpaceID(1), SpaceID(2)],
            currentSpace: SpaceID(1),
            active: active
        )
    }

    /// 2560×1440，放在第一块右边，没有菜单栏。
    private static func secondDisplay(active: Bool) -> DisplayInfo {
        display(
            "second",
            frame: Rect(x: 1920, y: 0, width: 2560, height: 1440),
            visibleFrame: Rect(x: 1920, y: 0, width: 2560, height: 1440),
            menuBarHeight: 0,
            spaces: [SpaceID(11), SpaceID(12), SpaceID(13)],
            currentSpace: SpaceID(12),
            active: active
        )
    }

    private static func window(
        _ id: WindowID,
        frame: Rect,
        minWidth: Double = 100,
        minHeight: Double = 100
    ) -> (LiveWindow, WindowLimits) {
        let facts = Window(
            id: id,
            pid: 999,
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            cgBounds: frame
        )
        let live = LiveWindow(
            facts: facts,
            frame: frame,
            title: "Synthetic",
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, WindowLimits(minWidth: minWidth, minHeight: minHeight))
    }

    @MainActor
    private static func managed(desktop: FakeDesktop, writer: FakeWindowWriter) -> ManagedWindows {
        ManagedWindows(
            snapshotRefreshIntervalMilliseconds: 100_000,
            desktop: desktop,
            writer: writer
        )
    }

    /// 走引擎真实的布局应用：屏幕几何来自假读数的 `displays()`。
    @MainActor
    private static func applyLayout(
        tree: ContainerTree,
        desktop: FakeDesktop,
        writer: FakeWindowWriter,
        diagnostics: FakeDiagnostics
    ) {
        LayoutApplier.apply(
            tree: tree,
            managed: managed(desktop: desktop, writer: writer),
            config: config,
            geometry: ScreenGeometry.target(in: desktop.displays()),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )
    }

    // MARK: - 1. 目标显示器是第一块

    @Test("layout uses the active display's visible frame (first display active)")
    @MainActor
    func layoutUsesFirstDisplayVisibleFrame() throws {
        let id: WindowID = 5_300_001
        let first = Self.firstDisplay(active: true)
        let second = Self.secondDisplay(active: false)

        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([first, second])

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480))
        desktop.insert(live, limits: limits)

        let tree = ContainerTree(config: Self.config)
        tree.insertDwindle(windowIDs: [id], in: first.visibleFrame)

        Self.applyLayout(tree: tree, desktop: desktop, writer: writer, diagnostics: diagnostics)

        let placed = try #require(log.writes.last?.frame)
        #expect(placed.minX >= first.visibleFrame.minX)
        #expect(placed.minY >= first.visibleFrame.minY)
        #expect(placed.maxX <= first.visibleFrame.maxX)
        #expect(placed.maxY <= first.visibleFrame.maxY)
        #expect(!second.visibleFrame.contains(Point(x: placed.midX, y: placed.midY)))
    }

    // MARK: - 2. 目标显示器是第二块

    @Test("layout uses the second display when it is the active one")
    @MainActor
    func layoutUsesSecondDisplayVisibleFrame() throws {
        let id: WindowID = 5_300_002
        let first = Self.firstDisplay(active: false)
        let second = Self.secondDisplay(active: true)

        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([first, second])

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480))
        desktop.insert(live, limits: limits)

        let tree = ContainerTree(config: Self.config)
        tree.insertDwindle(windowIDs: [id], in: second.visibleFrame)

        Self.applyLayout(tree: tree, desktop: desktop, writer: writer, diagnostics: diagnostics)

        let placed = try #require(log.writes.last?.frame)
        #expect(placed.minX >= second.visibleFrame.minX)
        #expect(placed.minY >= second.visibleFrame.minY)
        #expect(placed.maxX <= second.visibleFrame.maxX)
        #expect(placed.maxY <= second.visibleFrame.maxY)
        #expect(!first.visibleFrame.contains(Point(x: placed.midX, y: placed.midY)))
    }

    // MARK: - 3. 点击命中与布局使用同一显示器

    @Test("a click on the second display hits the container the layout drew there")
    @MainActor
    func clickOnSecondDisplayHitsLayoutContainer() throws {
        let firstWindow: WindowID = 5_300_011
        let secondWindow: WindowID = 5_300_012
        let first = Self.firstDisplay(active: false)
        let second = Self.secondDisplay(active: true)

        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        desktop.setDisplays([first, second])

        let (firstLive, firstLimits) = Self.window(
            firstWindow,
            frame: Rect(x: 0, y: 0, width: 800, height: 600)
        )
        let (secondLive, secondLimits) = Self.window(
            secondWindow,
            frame: Rect(x: 1920, y: 0, width: 800, height: 600)
        )
        desktop.insert(firstLive, limits: firstLimits)
        desktop.insert(secondLive, limits: secondLimits)

        let trees = SpaceTrees(spaceID: SpaceID(1), config: Self.config)
        let tree = trees.currentTree
        tree.insertDwindle(windowIDs: [firstWindow, secondWindow], in: second.visibleFrame)

        let layouts = tree.computeLayout(in: second.visibleFrame)
        let rightLeaf = try #require(tree.allLeaves().max { lhs, rhs in
            (layouts[lhs.node.id]?.minX ?? 0) < (layouts[rhs.node.id]?.minX ?? 0)
        })
        let rightRect = try #require(layouts[rightLeaf.node.id])
        let clickPoint = Point(x: rightRect.midX, y: rightRect.midY)
        #expect(second.frame.contains(clickPoint), "the click must be on the second display")

        desktop.setPointerLocation(clickPoint)
        desktop.setFocused(rightLeaf.windowID)

        let leafLayouts = Dictionary(
            uniqueKeysWithValues: tree.allLeaves().compactMap { leaf in
                layouts[leaf.node.id].map { (leaf.node.id, $0) }
            }
        )
        let hit = try #require(
            ClickHitTest.hit(point: desktop.pointerLocation(), on: second, layouts: leafLayouts)
        )
        #expect(hit == rightLeaf.node.id)
        #expect(layouts[hit]?.contains(clickPoint) == true)

        let managed = Self.managed(desktop: desktop, writer: writer)
        let focus = FocusController(
            trees: trees,
            managed: managed,
            desktop: desktop,
            writer: writer
        )
        focus.checkAndUpdateFocus(fromClick: true, config: Self.config)

        #expect(trees.currentTree.focusedNodeID == rightLeaf.node.id)
        #expect(focus.owner == .tiling(rightLeaf.node.id))
    }

    // MARK: - 3b. 非主屏上的 AppKit Y 翻转用主屏高度

    @Test("AppKit flip uses the primary screen height, not the target display height")
    func appKitFlipUsesPrimaryScreenHeight() {
        let first = Self.firstDisplay(active: false)
        let second = Self.secondDisplay(active: true)
        let geometry = ScreenGeometry.target(in: [first, second])

        #expect(geometry.display.id == second.id)
        // 主屏高 1080；目标屏高 1440。用目标屏高度翻转会把落点整体下移 360。
        #expect(geometry.appKitFlipHeight == 1080)

        let engineRect = Rect(x: 2000, y: 100, width: 400, height: 200)
        #expect(geometry.appKitRect(for: engineRect) == Rect(x: 2000, y: 780, width: 400, height: 200))
    }

    // MARK: - 4. 切换 Space 明确返回不支持

    @Test("switching a Space is explicitly unsupported, not a silent no-op")
    func switchingSpaceIsUnsupported() {
        let outcome = SystemDesktop().switchSpace(
            to: SpaceID(999),
            on: DisplayID("no-such-display")
        )
        #expect(outcome == .unsupported)
    }
}
