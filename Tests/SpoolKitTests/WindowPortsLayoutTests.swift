import Testing
import Foundation
import SpoolKit
@testable import SpoolCore
import SpoolSettings

/// 用假桌面驱动整趟布局：断言"真实窗口最后落在哪、写入器收到什么、报告了什么级别的事件"。
///
/// Tracing:
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — 布局应用只经 `DesktopReading` 读、经
///   `WindowWriting` 写。
/// - `Sources/SpoolKit/OS/DesktopReading.swift`、`WindowWriting.swift` — 引擎与系统之间的两条接口。
/// - `.scratch/architecture-reset/issues/02-window-facts-split.md` — 测试一节。
///
/// 容器小于窗口最小尺寸时的"替身先呈现、真实窗口才停车"次序断言需要 ticket 04 才引入的替身 port，
/// 故意不在这里提前造。
@Suite("Layout runs entirely through injected desktop ports")
struct WindowPortsLayoutTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
    private static let padding = LayoutPadding(all: 12)
    private static let config = LayoutConfig(padding: padding, gap: 12)

    /// 单个窗口占满 `screen` 去掉 padding 后的区域。
    private static let containerRect = Rect(
        x: 12,
        y: 12,
        width: 976,
        height: 776
    )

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

    private static func tree(with windowID: WindowID) -> ContainerTree {
        let tree = ContainerTree(config: config)
        tree.insertDwindle(windowIDs: [windowID], in: screen)
        return tree
    }

    @MainActor
    private static func managed(desktop: FakeDesktop, writer: FakeWindowWriter) -> ManagedWindows {
        ManagedWindows(
            snapshotRefreshIntervalMilliseconds: 100_000,
            desktop: desktop,
            writer: writer
        )
    }

    @MainActor
    private static func apply(
        tree: ContainerTree,
        managed: ManagedWindows,
        desktop: FakeDesktop,
        writer: FakeWindowWriter,
        diagnostics: FakeDiagnostics
    ) {
        let display = DisplayInfo(
            id: DisplayID("test"),
            frame: screen,
            visibleFrame: screen,
            menuBarHeight: 0,
            spaces: [SpaceID(1)],
            currentSpace: SpaceID(1),
            name: "Test",
            isActive: true
        )
        LayoutApplier.apply(
            tree: tree,
            managed: managed,
            config: config,
            geometry: ScreenGeometry.target(in: [display]),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )
    }

    // MARK: - 1. 容器装得下时，真实窗口被摆到容器矩形

    @Test("a window that fits its container is placed at the container rect")
    @MainActor
    func fittingWindowIsPlacedAtContainerRect() {
        let id: WindowID = 5_200_001
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480))
        desktop.insert(live, limits: limits)

        let managed = Self.managed(desktop: desktop, writer: writer)
        Self.apply(
            tree: Self.tree(with: id),
            managed: managed,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        #expect(log.writes == [
            .init(kind: .place, windowID: id, frame: Self.containerRect)
        ])
        #expect(desktop.window(id)?.frame == Self.containerRect)
    }

    // MARK: - 2. 窗口被外力挪走后，下一趟布局把它拉回

    @Test("a window moved by the outside world is pulled back on the next pass")
    @MainActor
    func externallyMovedWindowIsPulledBack() {
        let id: WindowID = 5_200_002
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480))
        desktop.insert(live, limits: limits)
        let tree = Self.tree(with: id)
        let managed = Self.managed(desktop: desktop, writer: writer)

        Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)

        // 用户拖动标题栏，把窗口挪离容器。
        desktop.moveExternally(id, to: Rect(x: 420, y: 300, width: 976, height: 776))

        Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)

        #expect(log.writes.count == 2, "the second pass must write the window back")
        #expect(log.writes.last?.frame == Self.containerRect)
        #expect(desktop.window(id)?.frame == Self.containerRect)
    }

    // MARK: - 3. 写入被系统拒绝时，报告一条 error 级事件

    @Test("a refused write is reported as one error-level diagnostic")
    @MainActor
    func refusedWriteIsReported() {
        let id: WindowID = 5_200_003
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480))
        desktop.insert(live, limits: limits)
        writer.reject(id)

        let managed = Self.managed(desktop: desktop, writer: writer)
        Self.apply(
            tree: Self.tree(with: id),
            managed: managed,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.count == 1)
        #expect(errors.first?.fields["window"] == "\(id.rawValue)")
        #expect(errors.first?.fields["reason"] != nil, "the report must say why the write failed")
    }

    // MARK: - 4. 窗口因跳过条件成立而不动时，不产生写请求

    @Test("a second pass over an unchanged window issues no write")
    @MainActor
    func unchangedWindowCostsNoWrite() {
        let id: WindowID = 5_200_004
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480))
        desktop.insert(live, limits: limits)
        let tree = Self.tree(with: id)
        let managed = Self.managed(desktop: desktop, writer: writer)

        Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)
        let writesAfterFirstPass = log.writes.count
        #expect(writesAfterFirstPass == 1)

        Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)

        #expect(log.writes.count == writesAfterFirstPass, "an in-place window must not be written again")
    }
}
