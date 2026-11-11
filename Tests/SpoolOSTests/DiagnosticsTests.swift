import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 诊断 port：断言"引擎自己出了问题时会留下什么证据、证据落在哪一档、哪些字段不许公开"。
///
/// 旧的静默失败模式自己抓自己的异常（`try?`），于是"系统拒绝了写入"与"什么也没发生"在日志上完全
/// 一样。这条 port 把两种事分开：级别由报告处定，调用点只说语义；字段分成公开与私有两套，因为窗口
/// 标题是用户内容，不该以明文进统一日志。
///
/// Tracing:
/// - `Sources/SpoolOS/OS/DiagnosticsReporting.swift` — 级别、事件、协议与语义方法。
/// - `Sources/SpoolOS/OS/UnifiedLogDiagnostics.swift` — 唯一的生产实现。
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

    // MARK: - 4. 系统拒绝写入 → 一条 error，不是 fault

    /// 应用把每一次宽度写入都改成另一个值，且差值超出尺寸容差：系统永久夹住这次写入。
    ///
    /// 与布局收敛那两条测试（`LayoutConvergenceTests`）的分工：那边钉"不再重写、只报一次"，这里钉
    /// "报在哪一档"——系统给了否定答复，这不是我们的不变量破了。
    @Test("a write the system keeps clamping reports one error and no fault")
    @MainActor
    func clampedWriteReportsErrorNotFault() {
        let id: WindowID = 5_300_005
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480), title: "Clamped")
        desktop.insert(live, limits: limits)
        desktop.clampFrame(id, to: Rect(x: 500, y: 400, width: 644, height: 480))

        let managed = Self.managed(desktop: desktop, writer: writer)
        let tree = Self.tree(with: id)

        for _ in 1...4 {
            Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)
        }

        #expect(
            log.writes.count <= ManagedWindows.unconfirmedRetryLimit,
            "a write the system keeps clamping must stop being issued, got \(log.writes.count)"
        )

        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.count == 1, "giving up on a window is reported exactly once, got \(errors.count)")
        #expect(errors.first?.fields["window"] == "\(id.rawValue)")

        let faults = log.diagnostics.filter { $0.level == .fault }
        #expect(faults.isEmpty, "a system refusal is not an invariant break, got \(faults.map(\.message))")
    }

    /// 连位置都读不到：系统不让我们看这个窗口在哪，同样是它没照办，不是我们的不变量破了。
    @Test("a frame that cannot be read reports one error and no fault")
    @MainActor
    func unreadableFrameReportsErrorNotFault() {
        let id: WindowID = 5_300_006
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480), title: "Unreadable")
        desktop.insert(live, limits: limits)
        desktop.makeFrameUnreadable(id)

        let managed = Self.managed(desktop: desktop, writer: writer)
        let tree = Self.tree(with: id)

        for _ in 1...4 {
            Self.apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)
        }

        #expect(
            log.writes.count <= ManagedWindows.unconfirmedRetryLimit,
            "an unreadable frame must not be rewritten every pass, got \(log.writes.count)"
        )

        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.count == 1, "giving up on a window is reported exactly once, got \(errors.count)")
        #expect(errors.first?.fields["window"] == "\(id.rawValue)")

        let faults = log.diagnostics.filter { $0.level == .fault }
        #expect(faults.isEmpty, "an unreadable frame is not an invariant break, got \(faults.map(\.message))")
    }

    /// 两种情形的措辞必须能区分：读不到要问 Accessibility，读到了不符要问这个应用。
    @Test("an unreadable frame and a clamped frame are reported with different messages")
    @MainActor
    func unconfirmedMessagesDistinguishTheTwoCauses() {
        let clamped = Self.giveUpMessage(id: 5_300_007) { desktop, id in
            desktop.clampFrame(id, to: Rect(x: 500, y: 400, width: 644, height: 480))
        }
        let unreadable = Self.giveUpMessage(id: 5_300_008) { desktop, id in
            desktop.makeFrameUnreadable(id)
        }

        #expect(clamped != unreadable, "the two causes must not read the same, both said \(clamped)")
        #expect(
            clamped.contains("not as requested"),
            "a clamped write must say the system gave another value, got \(clamped)"
        )
        #expect(
            unreadable.contains("unreadable"),
            "an unreadable frame must say it could not be read, got \(unreadable)"
        )
    }

    /// 跑到停手那一趟，返回它报出的那条 error 的措辞。
    @MainActor
    private static func giveUpMessage(
        id: WindowID,
        prepare: (FakeDesktop, WindowID) -> Void
    ) -> String {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480), title: "Unconfirmed")
        desktop.insert(live, limits: limits)
        prepare(desktop, id)

        let managed = managed(desktop: desktop, writer: writer)
        let tree = tree(with: id)

        for _ in 1...4 {
            apply(tree: tree, managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)
        }

        return log.diagnostics.last { $0.level == .error }?.message ?? ""
    }

    // MARK: - 5. 真不变量破裂仍然是 fault

    /// 降级只降"系统拒绝写入"这一档，不能把 `fault` 整档废掉。
    ///
    /// 第 2 条测试已经断言了那一条 `fault` 的存在；这一条再钉住另一半——它**不是**一条 `error`。少了
    /// 半个断言，"全都报 error"这个改法也能让第 2 条绿，而 `fault` 就悄悄失去唯一的呼叫点了。
    @Test("a window the tree still holds after it closed is a fault and not an error")
    @MainActor
    func closedWindowStillInTreeIsNotReportedAsError() {
        let id: WindowID = 5_300_009
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Rect(x: 500, y: 400, width: 640, height: 480), title: "Gone")
        desktop.insert(live, limits: limits)

        let model = WindowModel(config: Self.config, desktop: desktop, writer: writer, diagnostics: diagnostics)
        model.tree.insertDwindle(windowIDs: [id], in: Self.screen)
        desktop.close(id)

        #expect(model.reconcileMembership(), "dropping a closed window is a membership change")

        let faults = log.diagnostics.filter { $0.level == .fault }
        #expect(faults.count == 1, "a stale member must leave exactly one fault")
        #expect(faults.first?.message == "window in tree is no longer open")
        #expect(faults.first?.fields["window"] == "\(id.rawValue)")

        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.isEmpty, "an invariant break must not be reported as a system refusal")
    }

    // MARK: - 6. 布局跳过 → 一条 debug，级别关掉时一条都不产生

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
