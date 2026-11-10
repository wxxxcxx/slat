import Testing
import Foundation
import SpoolKit
@testable import SpoolCore
import SpoolSettings

/// 诊断 port：断言"引擎自己出了问题时会留下什么证据、证据落在哪一档、哪些字段不许公开"。
///
/// 旧的静默失败模式自己抓自己的异常（`try?`），于是"系统拒绝了写入"与"什么也没发生"在日志上完全
/// 一样。这条 port 把两种事分开：级别由报告处定，调用点只说语义；字段分成公开与私有两套，因为窗口
/// 标题是用户内容，不该以明文进统一日志。
///
/// Tracing:
/// - `Sources/SpoolKit/OS/DiagnosticsReporting.swift` — 级别、事件、协议与语义方法。
/// - `Sources/SpoolKit/OS/UnifiedLogDiagnostics.swift` — 唯一的生产实现。
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — 写入失败与跳过点。
/// - `.scratch/architecture-reset/issues/06-diagnostics.md` — 测试一节。
@Suite("Engine failures are reported instead of swallowed")
struct DiagnosticsTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    /// 一个带标题的普通窗口。标题是断言"私有字段"的载体：它必须只出现在 `privateFields` 里。
    private static func window(_ id: WindowID, frame: Rect, title: String) -> (LiveWindow, WindowLimits) {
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
            title: title,
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, WindowLimits(minWidth: 100, minHeight: 100))
    }

    private static func display(space: SpaceID = SpaceID(1), active: Bool = true) -> DisplayInfo {
        DisplayInfo(
            id: DisplayID("test"),
            frame: screen,
            visibleFrame: screen,
            menuBarHeight: 0,
            spaces: [space],
            currentSpace: space,
            name: "Test",
            isActive: active
        )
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

    // MARK: - 1. 写入被系统拒绝 → 一条 error，窗口标识与原因公开，标题只进私有字段

    @Test("a refused write reports one error and keeps the window title private")
    @MainActor
    func refusedWriteReportsErrorWithPrivateTitle() {
        let id: WindowID = 5_300_001
        let title = "Untitled — secret document"
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480), title: title)
        desktop.insert(live, limits: limits)
        writer.reject(id)

        Self.apply(
            tree: Self.tree(with: id),
            managed: Self.managed(desktop: desktop, writer: writer),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.count == 1, "one refused write must leave exactly one error")
        #expect(errors.first?.fields["window"] == "\(id.rawValue)")
        #expect(errors.first?.fields["reason"] != nil, "the report must say why the write failed")
        #expect(errors.first?.privateFields["title"] == title, "the title belongs in the private fields")
        #expect(errors.first?.fields["title"] == nil, "the title must never leak into the public fields")
    }

    // MARK: - 2. 树里握着已关闭的窗口 → 一条 fault

    @Test("a window that closed while the tree still holds it reports one fault")
    @MainActor
    func closedWindowStillInTreeReportsFault() {
        let id: WindowID = 5_300_002
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480), title: "Closing")
        desktop.insert(live, limits: limits)

        let model = WindowModel(config: Self.config, desktop: desktop, writer: writer, diagnostics: diagnostics)
        model.tree.insertDwindle(windowIDs: [id], in: Self.screen)

        // 系统把窗口关掉了，树里那条记录就没依据了。
        desktop.close(id)

        #expect(model.reconcileMembership(), "dropping a closed window is a membership change")

        let faults = log.diagnostics.filter { $0.level == .fault }
        #expect(faults.count == 1, "a stale member must leave exactly one fault")
        #expect(faults.first?.fields["window"] == "\(id.rawValue)")
    }

    // MARK: - 3. 切 Space → 一条 notice

    @Test("switching Spaces reports one notice")
    @MainActor
    func spaceSwitchReportsNotice() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let coordinator = TilingCoordinator(
            config: Self.config,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        // 系统切到了另一个 Space：协调器下次对账时才会发现。
        desktop.setDisplays([Self.display(space: SpaceID(2), active: true)])
        coordinator.handleSpaceChanged()

        let notices = log.diagnostics.filter { $0.level == .notice }
        #expect(notices.count == 1, "a Space switch must leave exactly one notice")
        #expect(notices.first?.fields["space"] == "2")
    }

    // MARK: - 4. 布局跳过 → 一条 debug，级别关掉时一条都不产生

    @Test("a skipped window reports one debug event only while debug is enabled")
    @MainActor
    func skippedWindowReportsDebugOnlyWhenEnabled() {
        let id: WindowID = 5_300_004
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480), title: "Skipped")
        desktop.insert(live, limits: limits)

        let managed = Self.managed(desktop: desktop, writer: writer)
        let tree = Self.tree(with: id)

        // 第二趟：几何与记录都没变，窗口就地不动，于是这一趟跳过它。
        Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)
        Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)

        let debugEvents = log.diagnostics.filter { $0.level == .debug }
        #expect(debugEvents.count == 1, "the second pass must leave exactly one skipped-window debug event")
        #expect(debugEvents.first?.fields["window"] == "\(id.rawValue)")
        #expect(debugEvents.first?.fields["reason"] == "already in place")

        // 关掉 `debug` 之后再跑一趟：同一处跳过必须一条都不产生，短路发生在构造事件之前。
        diagnostics.enabledLevels.remove(.debug)
        Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)

        let afterDisabling = log.diagnostics.filter { $0.level == .debug }
        #expect(afterDisabling.count == debugEvents.count, "a disabled debug level must cost zero new events")
    }
}
