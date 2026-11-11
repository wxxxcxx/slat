import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 复原写入的成败要看**读回来的位置**，而不是"写入有没有抛错"。
///
/// 这一组测试站在 `TilingCoordinator.gracefulRestore()` 这个公开接缝上，因为用户看到的结果
/// 取决于"逐窗口写入 → 复原计数 → 汇总诊断"三处的合成，只测最里面一层就漏掉转发。
///
/// 被钉住的那个缺陷（09 号票）：一次尺寸写入会把窗口原点弹回缩放前的位置，于是三次写入全部
/// 返回成功、尺寸到了、原点没到。旧实现的读回只比尺寸，于是把它判成成功；`gracefulRestore`
/// 又丢掉了返回值，最后 `spool quit` 打印 ✅ —— 4 个停放窗口里 2 个仍留在屏外。
///
/// Tracing:
/// - `Sources/SpoolCore/Runtime/SafetyRestorer.swift` — 按读回位置判成败，有界重试。
/// - `Sources/SpoolCore/TilingCoordinator.swift` — 复原计数与汇总诊断。
/// - `Sources/SpoolOS/OS/WindowWriting.swift` — `WindowWriteTolerance.origin` / `.size`。
/// - `.scratch/standin-spaces/issues/09-graceful-restore-misses-parked-windows.md` — 测试一节。
@Suite("Graceful restore verifies where the window actually landed")
struct GracefulRestoreTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)

    /// `gracefulRestore` 的目标矩形，与实现同一算式：可见区域中点各减 350 / 250，700×500。
    private static let restoreRect = Rect(x: 150, y: 150, width: 700, height: 500)

    private static func display() -> DisplayInfo {
        let space = SpaceID(1)
        return DisplayInfo(
            id: DisplayID("test"),
            frame: screen,
            visibleFrame: screen,
            menuBarHeight: 0,
            spaces: [space],
            currentSpace: space,
            name: "Test",
            isActive: true
        )
    }

    /// 一个最小尺寸远大于容器的窗口：布局必然把它降级成 State 3 并停到离屏。
    ///
    /// 停放是 `gracefulRestore` 的输入条件——它只处理"有替身"的窗口，而替身只在四态判定把真实
    /// 窗口停出去之后才存在。所以夹具让引擎自己走出这一步，而不是手写成员：手写会绕过"什么算被
    /// 停放"这条判据，而那正是 05 号票修过的地方。
    private static func tooBigWindow(_ id: WindowID) -> (LiveWindow, WindowLimits) {
        let frame = Rect(x: 0, y: 0, width: 2400, height: 1600)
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
            title: "Too big \(id.rawValue)",
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, WindowLimits(minWidth: 1200, minHeight: 900))
    }

    /// 一台装好假实现的引擎，加上测试要断言"写入怎么失败、窗口最后落在哪"时需要的那些引用。
    ///
    /// 三个假实现都由测试持有：注入用的接口不是"读回来问引擎"的接口，而这一组测试要看的正是
    /// 假实现那一侧的事实——谁的写入被拒了、窗口的几何最后是什么。用结构体而不是元组，
    /// 是因为这五样东西都要被逐条读，位置解构读不出意图。
    @MainActor
    struct Engine {
        let coordinator: TilingCoordinator
        let desktop: FakeDesktop
        let writer: FakeWindowWriter
        let log: OrderedEventLog
        /// 唯一那个被停放的窗口。
        let window: WindowID
    }

    /// 一整台引擎，接上假读数、假写入与假诊断，并让唯一的窗口进入停放态。
    @MainActor
    private static func parkedEngine() -> Engine {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([display()])

        let id: WindowID = 5_500_000
        let (live, limits) = tooBigWindow(id)
        desktop.insert(live, limits: limits)

        // 截图必须也是假的：这台机器上命令行进程拿不到屏幕录制权限（`CGPreflightScreenCaptureAccess()`
        // 为假），真的 `SystemCapture` 会给停放中的窗口报一条 `缺屏幕录制权限` 的 error，混进
        // 这一组测试对诊断的断言里。
        //
        // 且必须让它拍得到：后台截图 worker 的定时器在测试自己的线程之外跑，一条"拍不到"的 `debug`
        // 会随时机插进诊断列表，于是"复原成功一声不响"那条断言会随调度抖动红绿不定。
        let capture = FakeCapture(log: log)
        capture.succeed(
            id,
            with: WindowScreenshot(data: Data([0x89, 0x50, 0x4E, 0x47]), pixelWidth: 1200, pixelHeight: 900)
        )

        let coordinator = TilingCoordinator(
            config: LayoutConfig(),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            capture: capture
        )
        coordinator.retileAll()

        return Engine(coordinator: coordinator, desktop: desktop, writer: writer, log: log, window: id)
    }

    // MARK: - 1. 只写进尺寸、原点被弹回 → 复原必须报失败

    @Test("a write that lands the size but not the origin is reported as unrestored")
    @MainActor
    func writeThatDropsOriginCountsAsUnrestored() {
        let engine = Self.parkedEngine()
        let id = engine.window

        // 先确认窗口确实被停放出去了：否则下面的断言什么也证明不了。
        #expect(engine.log.writes.contains { $0.windowID == id && $0.kind == .park },
                "the layout must have parked the window, otherwise there is nothing to restore")

        // 写入只改尺寸、不动原点：这正是真机上"尺寸 700×500、位置仍在离屏角"的形态。
        engine.writer.ignoreOrigin(id)

        let unrestored = engine.coordinator.gracefulRestore()

        #expect(engine.log.writes.contains { $0.windowID == id && $0.kind == .place },
                "the restore must have attempted a write for the parked window")
        #expect(unrestored == 1, "a window whose origin did not move must not be counted as restored")
        #expect(engine.desktop.window(id)?.frame?.origin != Self.restoreRect.origin,
                "the fake kept the old origin, so the window never landed")
    }

    // MARK: - 2. 复原失败要报 error 级诊断，带窗口标识与原因

    @Test("an unrestored window produces one error diagnostic carrying its identifier")
    @MainActor
    func unrestoredWindowReportsOneErrorDiagnostic() {
        let engine = Self.parkedEngine()
        let id = engine.window
        engine.writer.ignoreOrigin(id)

        _ = engine.coordinator.gracefulRestore()

        let named = engine.log.diagnostics.filter {
            $0.level == .error && $0.fields[DiagnosticField.window] == "\(id.rawValue)"
        }
        #expect(named.count == 1, "exactly one window-level error for the one window that did not come back")
        #expect(named.first?.fields[DiagnosticField.reason] != nil,
                "the reason field is what tells the user whether the system refused or the window ignored it")
    }

    // MARK: - 3. 全部成功 → 不产生诊断

    @Test("a restore where every window lands produces no diagnostic at all")
    @MainActor
    func successfulRestoreProducesNoDiagnostics() {
        let engine = Self.parkedEngine()
        let id = engine.window
        // 装配阶段（`retileAll()`）自己会产生诊断，那不是复原路径的输出。所以只比复原前后
        // 的差额：这条测试要保证的是"复原成功时一声不响"。
        let before = engine.log.diagnostics.count

        let unrestored = engine.coordinator.gracefulRestore()

        #expect(unrestored == 0, "the fake honours writes, so the window lands exactly on the target rect")
        let frame = engine.desktop.window(id)?.frame
        #expect(frame?.x == Self.restoreRect.x, "the window must be at the restore origin")
        #expect(frame?.y == Self.restoreRect.y, "the window must be at the restore origin")
        #expect(engine.log.diagnostics.count == before,
                "a successful restore must not add a single diagnostic")
    }

    // MARK: - 4. 写入被系统拒绝 → 仍然计入未复原，且报的是拒绝

    @Test("a refused write counts as unrestored and is reported as a refusal")
    @MainActor
    func refusedWriteCountsAsUnrestored() {
        let engine = Self.parkedEngine()
        let id = engine.window
        engine.writer.reject(id)

        let unrestored = engine.coordinator.gracefulRestore()

        #expect(unrestored == 1, "a refused write means the window did not come back")
        let refusals = engine.log.diagnostics.filter {
            $0.level == .error && $0.message == "window write refused"
        }
        #expect(refusals.count == 1, "a refusal is reported as a refusal, not as a silent no-op")
        #expect(refusals.first?.fields[DiagnosticField.window] == "\(id.rawValue)")
    }

    // MARK: - 5. 重试：第一次只写进一半、第二次才对 → 算复原成功

    @Test("a window that only lands once the origin write is honoured counts as restored")
    @MainActor
    func windowThatLandsOnceOriginIsHonouredIsRestored() {
        let engine = Self.parkedEngine()
        let id = engine.window

        engine.writer.ignoreOrigin(id)
        let first = engine.coordinator.gracefulRestore()
        #expect(first == 1, "while the origin is ignored the window cannot land, so it is unrestored")

        // 真机上"整协议重发之后到位"是常态（Ghostty 1 次、Zed 3 次）。这里让原点从此可写，
        // 于是下一次复原应当到位且不报诊断。
        engine.writer.honorOrigin(id)
        let second = engine.coordinator.gracefulRestore()
        #expect(second == 0, "once the origin is honoured the window lands and counts as restored")
        #expect(engine.desktop.window(id)?.frame?.origin == Self.restoreRect.origin,
                "the window must be exactly on the restore rect, not merely on screen")
    }
}
