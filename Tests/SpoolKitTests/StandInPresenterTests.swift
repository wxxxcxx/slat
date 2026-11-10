import Testing
import Foundation
import SpoolKit
@testable import SpoolCore
import SpoolSettings

/// 替身呈现 port：断言"这一趟布局对某个窗口立了什么替身、摆在哪个矩形、按什么顺序"。
///
/// 四态判定本身是纯函数，已有它自己的测试；这里测的是它的结果怎么传到引擎之外——经一条 port，
/// 而不是直接 new 一个窗口子类。次序不变量（先盖后移）第一次成为可断言的事实，而不是注释里的约定。
///
/// Tracing:
/// - `Sources/SpoolCore/UI/StandInPresenter.swift` — 协议与两个内容取值。
/// - `Sources/SpoolCore/UI/SystemStandInPresenter.swift` — 唯一 new 替身窗口的地方。
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — 两个代理分支只经 port 表达呈现。
/// - `.scratch/architecture-reset/issues/04-standin-presenter.md` — 测试一节。
@Suite("Stand-in presentation goes through a port")
struct StandInPresenterTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    private static func display() -> DisplayInfo {
        DisplayInfo(
            id: DisplayID("test"),
            frame: screen,
            visibleFrame: screen,
            menuBarHeight: 0,
            spaces: [SpaceID(1)],
            currentSpace: SpaceID(1),
            name: "Test",
            isActive: true
        )
    }

    /// 一个最小尺寸比容器大的窗口：容器装不下它，必然降级成代理。
    private static func tooBigWindow(_ id: WindowID, frame: Rect) -> (LiveWindow, WindowLimits) {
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
        return (live, WindowLimits(minWidth: 1500, minHeight: 1200))
    }

    /// 一个能被容器装下的窗口。
    private static func fittingWindow(_ id: WindowID, frame: Rect) -> (LiveWindow, WindowLimits) {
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
        return (live, WindowLimits(minWidth: 100, minHeight: 100))
    }

    @MainActor
    private static func apply(
        tree: ContainerTree,
        desktop: FakeDesktop,
        writer: FakeWindowWriter,
        presenter: FakeStandInPresenter,
        diagnostics: FakeDiagnostics
    ) {
        let managed = ManagedWindows(
            snapshotRefreshIntervalMilliseconds: 100_000,
            desktop: desktop,
            writer: writer,
            standIns: presenter
        )
        LayoutApplier.apply(
            tree: tree,
            managed: managed,
            config: config,
            geometry: ScreenGeometry.target(in: [display()]),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )
    }

    /// 一条布局，只有一个叶容器，容器矩形 = 屏幕内缩 padding。
    private static func singleLeafTree(_ id: WindowID) -> ContainerTree {
        let tree = ContainerTree(config: config)
        tree.insertDwindle(windowIDs: [id], in: screen)
        return tree
    }

    // MARK: - 1. 模糊截图代理

    @Test("a blur snapshot proxy presents a snapshot at the container rect")
    @MainActor
    func blurSnapshotProxyPresentsSnapshotAtContainerRect() throws {
        let id: WindowID = 5_400_001
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        desktop.insert(live, limits: limits)

        let tree = Self.singleLeafTree(id)
        let layouts = tree.computeLayout(in: Self.screen)
        let containerRect = try #require(layouts[tree.allLeaves()[0].node.id])

        Self.apply(tree: tree, desktop: desktop, writer: writer, presenter: presenter, diagnostics: diagnostics)

        let presented = try #require(log.standIns.first)
        #expect(presented.windowID == id)
        #expect(presented.frame == containerRect, "the stand-in covers the container rect, not the parking rect")
        #expect(presented.kind == .present(.snapshot(nil)), "no frame has been captured yet, so the content is a snapshot without one")
    }

    // MARK: - 2. 纯图标代理

    @Test("a container below the icon-only threshold presents an icon-only stand-in")
    @MainActor
    func iconOnlyProxyPresentsIconOnly() throws {
        let id: WindowID = 5_400_002
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)

        // 容器比 `iconOnlyThreshold` 窄：四态降级到纯图标。
        let tinyScreen = Rect(x: 0, y: 0, width: 180, height: 140)
        let tinyConfig = LayoutConfig(padding: .zero, gap: 0)

        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        desktop.insert(live, limits: limits)

        let tree = ContainerTree(config: tinyConfig)
        tree.insertDwindle(windowIDs: [id], in: tinyScreen)

        let managed = ManagedWindows(
            snapshotRefreshIntervalMilliseconds: 100_000,
            desktop: desktop,
            writer: writer,
            standIns: presenter
        )
        LayoutApplier.apply(
            tree: tree,
            managed: managed,
            config: tinyConfig,
            geometry: ScreenGeometry.target(in: [
                DisplayInfo(
                    id: DisplayID("tiny"),
                    frame: tinyScreen,
                    visibleFrame: tinyScreen,
                    menuBarHeight: 0,
                    spaces: [SpaceID(1)],
                    currentSpace: SpaceID(1),
                    name: "Tiny",
                    isActive: true
                )
            ]),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        let presented = try #require(log.standIns.first)
        #expect(presented.kind == .present(.iconOnly))
        #expect(presented.frame == tinyScreen)
    }

    // MARK: - 3. 回到能装下时销毁一次

    @Test("a window that fits again dismisses its stand-in exactly once")
    @MainActor
    func returningToFittingStateDismissesOnce() throws {
        let id: WindowID = 5_400_003
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)

        // 第一趟：装不下，立替身。
        let (bigLive, bigLimits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        desktop.insert(bigLive, limits: bigLimits)

        let tree = Self.singleLeafTree(id)
        Self.apply(tree: tree, desktop: desktop, writer: writer, presenter: presenter, diagnostics: diagnostics)

        #expect(log.standIns.contains { $0.kind == .present(.snapshot(nil)) })

        // 第二趟：窗口自己缩小了，容器装得下。桌面读数换成能装下的限制。
        let (smallLive, smallLimits) = Self.fittingWindow(id, frame: Rect(x: 0, y: 0, width: 800, height: 600))
        desktop.insert(smallLive, limits: smallLimits)

        Self.apply(tree: tree, desktop: desktop, writer: writer, presenter: presenter, diagnostics: diagnostics)

        let dismissals = log.standIns.filter { $0.kind == .dismiss }
        #expect(dismissals.count == 1, "exactly one dismiss, not one per pass")
        #expect(dismissals[0].windowID == id)
    }

    // MARK: - 4. 次序：present 先于 park

    @Test("the stand-in is presented before the real window is parked")
    @MainActor
    func presentPrecedesRealWindowPark() throws {
        let id: WindowID = 5_400_004
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        desktop.insert(live, limits: limits)

        let tree = Self.singleLeafTree(id)
        Self.apply(tree: tree, desktop: desktop, writer: writer, presenter: presenter, diagnostics: diagnostics)

        let events = log.events
        let presentIndex = try #require(events.firstIndex { event in
            guard case .standIn(let standIn) = event, standIn.kind == .present(.snapshot(nil)) else { return false }
            return true
        })
        let parkIndex = try #require(events.firstIndex { event in
            guard case .write(let write) = event, write.kind == .park, write.windowID == id else { return false }
            return true
        })

        #expect(presentIndex < parkIndex, "the stand-in must cover the container before the real window leaves it")
    }
}
