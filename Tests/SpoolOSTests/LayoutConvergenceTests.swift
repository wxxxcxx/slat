import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 系统没有照办一次布局写入时，布局必须收敛：要么接受它给的尺寸，要么停手。
///
/// Tracing:
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — `liveWindowIsInPlace` 的尺寸容差，以及
///   `apply` 循环里"连续没确认到位就停手"的那一步。
/// - `Sources/SpoolCore/Floating/ManagedWindows.swift` — 连续未确认到位的计数。
/// - `Sources/SpoolOS/WindowManager/SystemWindowWriter.swift` — 写后读回的 2.0 阈值。
/// - `.scratch/standin-spaces/issues/03-finder-min-size-overflow.md` — 范围与验收。
///
/// 所有窗口标识都是 5_300_xxx 量级，不可能命中真机上的窗口，所以这个文件不会碰到它跑在什么机器上。
@Suite("布局在系统不服从一次写入时收敛")
struct LayoutConvergenceTests {

    // MARK: - Fixture

    /// 四边 12 的 padding，于是容器比屏幕窄、矮各 24。
    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    /// 屏幕 952×518 时容器正好 928×494：容差测试要的是能精确算出差值的一档宽度。
    private static let screen = Rect(x: 0, y: 0, width: 952, height: 518)

    /// `screen` 上去掉 padding 后的容器。
    private static let containerRect = Rect(x: 12, y: 12, width: 928, height: 494)

    private static func window(
        _ id: WindowID,
        frame: Rect,
        minWidth: Double = 100,
        minHeight: Double = 100,
        maxWidth: Double? = nil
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
        let limits = WindowLimits(minWidth: minWidth, minHeight: minHeight, maxWidth: maxWidth)
        return (live, limits)
    }

    private static func tree(with windowID: WindowID, in screen: Rect = LayoutConvergenceTests.screen) -> ContainerTree {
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
        screen: Rect = LayoutConvergenceTests.screen,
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

    // MARK: - 1. 系统把宽度夹住时，下一趟不再重写

    @Test("a width the system clamped to within the writer's own threshold is not rewritten")
    @MainActor
    func clampedWidthIsNotRewritten() {
        let id: WindowID = 5_300_001
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Self.containerRect)
        desktop.insert(live, limits: limits)

        let tree = Self.tree(with: id)
        let managed = Self.managed(desktop: desktop, writer: writer)

        Self.apply(
            tree: tree,
            managed: managed,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        // 系统把这次 928 宽的写入夹到 930：差 2.0，正是 `SystemWindowWriter` 认为"写成功"的那一档。
        // 原点锚在请求值上（先写位置成功、再写尺寸被夹），所以四个边里只有宽度变了。
        desktop.setFrame(Rect(x: 12, y: 12, width: 930, height: 494), for: id)
        let writesAfterFirstPass = log.writes.count
        #expect(writesAfterFirstPass == 1)

        Self.apply(
            tree: tree,
            managed: managed,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        #expect(
            log.writes.count == writesAfterFirstPass,
            "a 2.0-point clamp is inside the tolerance the writer itself accepts, so a second pass has nothing to do"
        )
    }

    // MARK: - 2. 放宽尺寸不等于放宽位置

    @Test("a window the user dragged two points sideways is still pulled back")
    @MainActor
    func draggedWindowIsStillPulledBack() {
        let id: WindowID = 5_300_002
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Self.containerRect)
        desktop.insert(live, limits: limits)

        let tree = Self.tree(with: id)
        let managed = Self.managed(desktop: desktop, writer: writer)

        Self.apply(
            tree: tree,
            managed: managed,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        // 差 2.0：正好等于尺寸容差、超出位置容差。尺寸的放宽不能顺手把位置也放宽。
        desktop.setFrame(
            Rect(x: Self.containerRect.x + 2.0, y: Self.containerRect.y, width: Self.containerRect.width, height: Self.containerRect.height),
            for: id
        )
        let writesAfterFirstPass = log.writes.count
        #expect(writesAfterFirstPass == 1)

        Self.apply(
            tree: tree,
            managed: managed,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        #expect(log.writes.count == writesAfterFirstPass + 1, "a 2.0-point origin offset is outside the position tolerance")
        #expect(log.writes.last?.frame == Self.containerRect)
        #expect(desktop.window(id)?.frame == Self.containerRect)
    }

    // MARK: - 3. 读得到、但持续与请求不符时停手

    @Test("a frame that never matches its request stops being rewritten and is reported once as an error")
    @MainActor
    func persistentlyMismatchedFrameGivesUp() {
        let id: WindowID = 5_300_003
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        // 容器 927×494：系统把这个宽度的写入夹到 930，差 3.0 超出尺寸容差，于是每一趟都判"没到位"。
        let narrowScreen = Rect(x: 0, y: 0, width: 951, height: 518)
        let narrowContainer = Rect(x: 12, y: 12, width: 927, height: 494)
        let (live, limits) = Self.window(id, frame: narrowContainer)
        desktop.insert(live, limits: limits)
        desktop.clampFrame(id, to: Rect(x: 12, y: 12, width: 930, height: 494))

        let tree = Self.tree(with: id, in: narrowScreen)
        let managed = Self.managed(desktop: desktop, writer: writer)

        for _ in 1...4 {
            Self.apply(
                tree: tree,
                screen: narrowScreen,
                managed: managed,
                desktop: desktop,
                writer: writer,
                diagnostics: diagnostics
            )
        }

        #expect(log.writes.count <= 2, "a write the system keeps refusing must stop being issued, got \(log.writes.count)")

        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.count == 1, "giving up on a window is reported exactly once, got \(errors.count)")
        #expect(errors.first?.fields["window"] == "\(id.rawValue)")
    }

    // MARK: - 4. 连位置都读不到时同样停手

    @Test("a window whose frame cannot be read stops being rewritten and is reported once as an error")
    @MainActor
    func unreadableFrameGivesUp() {
        let id: WindowID = 5_300_004
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)

        let (live, limits) = Self.window(id, frame: Self.containerRect)
        desktop.insert(live, limits: limits)
        desktop.makeFrameUnreadable(id)

        let tree = Self.tree(with: id)
        let managed = Self.managed(desktop: desktop, writer: writer)

        for _ in 1...4 {
            Self.apply(
                tree: tree,
                managed: managed,
                desktop: desktop,
                writer: writer,
                diagnostics: diagnostics
            )
        }

        #expect(log.writes.count <= 2, "an unreadable frame must not be rewritten every pass, got \(log.writes.count)")

        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.count == 1, "giving up on a window is reported exactly once, got \(errors.count)")
        #expect(errors.first?.fields["window"] == "\(id.rawValue)")
    }

    // MARK: - 5. 固定尺寸窗口的 State 2 不缩水

    @Test("a fixed-size window narrower than its container still targets its fixed width")
    func fixedSizeWindowKeepsItsWidth() {
        // 这条钉住根因 A 的现状（`.scratch/standin-spaces/issues/03-finder-min-size-overflow.md`）：
        // 固定尺寸窗口遇到只窄几点的容器时，是刻意允许它每侧探出最多 `fixedSizeShrinkSlack / 2` 点
        // 的，不是缺陷。修收敛判据时不要顺手把它改成"缩到容器里"。
        let state = TilingEvaluator.evaluate(
            limits: WindowLimits(minWidth: 930, minHeight: 200, maxWidth: 930, maxHeight: nil),
            containerRect: Rect(x: 0, y: 0, width: 927, height: 494),
            screenBounds: Rect(x: 0, y: 0, width: 1920, height: 1049)
        )

        guard case .centered(let frame, let containerRect) = state else {
            Issue.record("a fixed-size window in a slightly narrower container must stay centered, got \(state)")
            return
        }
        #expect(frame.width == 930, "the target width stays the window's fixed width, got \(frame.width)")
        #expect(frame.height == 494)
        #expect(frame.x == -1.5, "the overhang is split evenly, got x=\(frame.x)")
        #expect(containerRect == Rect(x: 0, y: 0, width: 927, height: 494))
    }
}
