import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 复原的**名单**与**成败判据**：哪些窗口要救，以及"救回来了"指的是什么。
///
/// 这一组测试钉住 10 号票真机验证剩下的两条残留，它们的方向相反：
///
/// - 假阴性：Telegram（`minHeight=550`）与 DeepSeek（`minHeight=600`）的原点已经到位，只是高度被
///   应用夹到 584 / 600，而旧判据要求整帧等于 `700×500` 的目标矩形，于是它报了"没回来"。用户看得见
///   那个窗口，日志却说它没回来——代价是这条诊断以后没人信。
/// - 静默漏掉：Zed 停在 `(1919,819)`、**没有任何替身**，而旧名单取的是 `presentedRects.keys`，
///   所以它连"尝试过"都不算，既不进 `unrestored` 计数也不报错。报了不该报的比这轻：后者让一次
///   失败的退出看起来像成功。
///
/// 两条修法各自不能把对方弄坏，所以这里还有一条反向对照：真的回不来的窗口必须仍然被报，
/// 否则"关掉报告"也能让前三条变绿。
///
/// Tracing:
/// - `Sources/SpoolCore/Runtime/SafetyRestorer.swift` — `gracefulRestore` 的名单与 `windowLanded`。
/// - `Sources/SpoolCore/Runtime/SafetyRestorer.swift` — `orphanRescue` 的几何判据（同一套，但排除
///   自己停的窗口；复原必须包含它们）。
/// - `.scratch/standin-spaces/issues/10-restore-misses-tiled-windows.md` — 测试一节。
@Suite("Graceful restore covers every offscreen managed window")
struct GracefulRestoreRosterTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)

    /// 假屏幕上的复原目标矩形，与实现同一算式：可见区域中点各减 350 / 250，700×500。
    private static let restoreRect = Rect(x: 150, y: 150, width: 700, height: 500)

    private static func display(_ bounds: Rect = screen) -> DisplayInfo {
        let space = SpaceID(1)
        return DisplayInfo(
            id: DisplayID("test"),
            frame: bounds,
            visibleFrame: bounds,
            menuBarHeight: 0,
            spaces: [space],
            currentSpace: space,
            name: "Test",
            isActive: true
        )
    }

    /// 一个普通窗口，带可选的尺寸限制。
    ///
    /// 尺寸限制是这一组测试的输入之一：被应用夹住的高度正是"限制 vs 目标矩形"的产物，夹具必须能
    /// 表达它，而不是在断言里假设。
    private static func window(
        _ id: WindowID,
        frame: Rect,
        title: String,
        limits: WindowLimits = WindowLimits(minWidth: 100, minHeight: 100)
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
            title: title,
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, limits)
    }

    /// 一整台引擎，接上假读数、假写入与假诊断。
    ///
    /// 截图也必须注入假的：命令行进程在这台机器上拿不到屏幕录制权限，真的 `SystemCapture` 会给停放中
    /// 的窗口报一条缺权限的 `error`，混进"复原成功一声不响"的断言里。截图内容对这些测试没有意义，
    /// 但没有它就没法把诊断列表当成干净的信道。
    @MainActor
    private static func engine(
        log: OrderedEventLog,
        desktop: FakeDesktop,
        writer: FakeWindowWriter,
        diagnostics: FakeDiagnostics,
        capture: FakeCapture
    ) -> TilingCoordinator {
        TilingCoordinator(
            config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            capture: capture
        )
    }

    @MainActor
    private struct Harness {
        let coordinator: TilingCoordinator
        let desktop: FakeDesktop
        let writer: FakeWindowWriter
        let log: OrderedEventLog
    }

    @MainActor
    private static func harness(_ bounds: Rect = screen) -> Harness {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        let capture = FakeCapture(log: log)
        desktop.setDisplays([display(bounds)])
        return Harness(
            coordinator: engine(
                log: log,
                desktop: desktop,
                writer: writer,
                diagnostics: diagnostics,
                capture: capture
            ),
            desktop: desktop,
            writer: writer,
            log: log
        )
    }

    /// 某窗口在 `since` 之后收到的复原写入（`place`）数量。
    ///
    /// 需要基线是因为夹具自己会让布局写一遍窗口（`retileAll()` 是"窗口真的被引擎纳管"这条前提的
    /// 唯一来源）。那些写入属于装配，不属于复原。
    private static func placeWrites(_ log: OrderedEventLog, for id: WindowID, since baseline: Int = 0) -> Int {
        log.writes.dropFirst(baseline).filter { $0.windowID == id && $0.kind == .place }.count
    }

    // MARK: - 1. 被应用夹高的窗口算复原成功

    /// Telegram / DeepSeek 的那条形态：目标 `700×500`，AX 接受写入，应用按自己的 `minHeight` 把它
    /// 夹到 `700×584`，原点正确落在屏内。用户看得见它，所以复原必须算成功、不许报 `error`。
    ///
    /// 夹具让布局真的走到 State 3（最小宽度 1200 装不进 1000 宽的屏幕），再用 `clampFrame` 表达
    /// "写入被接受、尺寸被应用改掉"——这正是 AX 在真机上的答复，不是杜撰的失败形态。
    @Test("a window the application clamps taller than the target still counts as restored")
    @MainActor
    func clampedHeightStillCountsAsRestored() {
        let h = Self.harness()
        let id: WindowID = 5_600_101

        // minWidth 装不进容器，于是布局把真实窗口停到离屏角、立一个替身。minHeight 550 是那次事故里
        // Telegram 的真实数值：它不允许窗口缩到目标高度 500。
        let (live, limits) = Self.window(
            id,
            frame: Rect(x: 0, y: 0, width: 1200, height: 900),
            title: "Telegram-ish",
            limits: WindowLimits(minWidth: 1200, minHeight: 550)
        )
        h.desktop.insert(live, limits: limits)
        h.coordinator.retileAll()

        #expect(h.log.writes.contains { $0.windowID == id && $0.kind == .park },
                "the layout must have parked the window, otherwise there is nothing to restore")

        // 应用按自己的最小高度把 700×500 顶成 700×584，原点照写。
        h.desktop.clampFrame(id, to: Rect(x: 150, y: 150, width: 700, height: 584))
        let before = h.log.diagnostics.count

        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 0, "the window is fully on screen, so the user can see it")
        let errors = h.log.diagnostics.dropFirst(before).filter { $0.level == .error }
        #expect(errors.isEmpty, "a restored window must not produce an error diagnostic")
        #expect(h.desktop.window(id)?.frame == Rect(x: 150, y: 150, width: 700, height: 584),
                "the origin is right and the frame is inside the visible area")
    }

    // MARK: - 2. 本来就在屏内的窗口不碰、不报

    /// 停在屏内、尺寸与任何目标矩形都不同的窗口（`455×238`，与那次日志里 spool 自己的替身同形）
    /// 不该被复原流程搬到屏幕中央，也不该产生诊断。
    ///
    /// 这条同时钉住一个很容易犯的错：把名单改成"所有受管窗口"之后，`spool quit` 会把用户摆好的
    /// 每个窗口都拽到屏幕中间。所以断言必须落在"没有对它写入"，而不只是"没有诊断"。
    @Test("a window already inside the visible frame is left alone and reported on not at all")
    @MainActor
    func windowAlreadyOnScreenIsLeftAlone() {
        let h = Self.harness()
        let onScreenID: WindowID = 5_600_201
        let offscreenID: WindowID = 5_600_202

        let (onScreen, onScreenLimits) = Self.window(
            onScreenID,
            frame: Rect(x: 500, y: 300, width: 455, height: 238),
            title: "In place"
        )
        h.desktop.insert(onScreen, limits: onScreenLimits)

        // 同一台桌面上再放一个真的在屏外的窗口：没有它，"什么都不写"也能让这条测试通过，
        // 而那正是"名单为空"的形态，不是我们要的行为。
        let (offscreen, offscreenLimits) = Self.window(
            offscreenID,
            frame: Rect(x: 500, y: 300, width: 700, height: 500),
            title: "Parked"
        )
        h.desktop.insert(offscreen, limits: offscreenLimits)

        // 先让布局真的纳管两个窗口（于是它们在分类缓存里），再把其中一个挪到屏外。顺序不能反：
        // 复原名单的判据是"我们的窗口且在屏外"，少了前半句这条测试就变成在验"名单为空"。
        h.coordinator.retileAll()
        h.desktop.moveExternally(offscreenID, to: Rect(x: 2000, y: 100, width: 700, height: 500))

        let before = h.log.diagnostics.count
        let writesBefore = h.log.writes.count

        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 0, "both windows are visible when the restore returns")
        #expect(h.log.diagnostics.count == before, "a restore where nothing is wrong reports nothing")
        #expect(Self.placeWrites(h.log, for: onScreenID, since: writesBefore) == 0,
                "an on-screen window must not be pulled to the centre of the screen")
        #expect(Self.placeWrites(h.log, for: offscreenID, since: writesBefore) > 0,
                "the offscreen window must still be moved back, otherwise this test proves nothing")
    }

    // MARK: - 3. 没有替身的屏外窗口也要被复原

    /// Zed `#5696` 的那条形态：受管、在屏外、**没有替身**。旧名单取 `presentedRects.keys`，于是它
    /// 完全不在复原名单里，既不进计数也不报错——退出时的失败是静默的。
    ///
    /// 位置用真机日志里的 `(1919,819)`：x 恰好是 1920 宽屏幕的停放 x，y 不是停放 y。
    ///
    /// Tracing: `~/.agents/workspace/notes/wxxxcxx--spool/10-diagnosis-notes.md`（已证/未证两栏）。
    @Test("an offscreen window with no stand-in is still pulled back")
    @MainActor
    func offscreenWindowWithoutStandInIsRestored() {
        let bounds = Rect(x: 0, y: 0, width: 1920, height: 1080)
        let h = Self.harness(bounds)
        let id: WindowID = 5_696

        let (live, limits) = Self.window(
            id,
            frame: Rect(x: 100, y: 100, width: 700, height: 500),
            title: "Zed"
        )
        h.desktop.insert(live, limits: limits)

        // 先让布局把窗口摆到树里的容器上，再把窗口挪到屏外：这就是 Zed 的形态——布局认定它"在位"，
        // 因此不会重写它，也没有替身。`moveExternally` 表达的正是"外力把它留在那里"。
        h.coordinator.retileAll()
        h.desktop.moveExternally(id, to: Rect(x: 1919, y: 819, width: 700, height: 500))

        #expect(!h.log.events.contains { event in
            if case .standIn(let standIn) = event { return standIn.windowID == id }
            return false
        }, "the fixture must have no stand-in for this window, otherwise it is not the Zed shape")

        let before = h.log.diagnostics.count
        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 0, "the window came back, so nothing is left offscreen")
        #expect(h.log.diagnostics.count == before, "bringing it back is reported only when it fails")
        let frame = h.desktop.window(id)?.frame
        #expect(frame == Rect(x: 610, y: 290, width: 700, height: 500),
                "the window must be moved to the restore rect, not left at (1919,819)")
    }

    // MARK: - 4. 真的回不来的窗口仍然被报

    /// 正向对照的反面：名单放宽之后，报告不能跟着松掉。系统拒绝一切写入的窗口必须报**恰好一条**
    /// `error`，并且让 `gracefulRestore()` 返回 1 —— 这正是 `spool quit` 用来判断该不该打印成功的
    /// 那个数。
    ///
    /// 假写入的 `reject` 是这台机器上 AX 拒绝写入（`-25200`）的替身：窗口还在，位置改不动。
    @Test("a window the system refuses to move is still reported exactly once")
    @MainActor
    func refusedWindowIsReportedExactlyOnce() {
        let h = Self.harness()
        let id: WindowID = 5_600_401

        let (live, limits) = Self.window(
            id,
            frame: Rect(x: 200, y: 100, width: 640, height: 480),
            title: "Immovable"
        )
        h.desktop.insert(live, limits: limits)

        // 先纳管、再让系统拒绝一切写入、最后把它挪到屏外：三段的顺序都有理由。反过来先拒绝的话，
        // `retileAll()` 自己那次布局写入也会失败，装配阶段的诊断就混进了"复原报了几条"的断言里。
        h.coordinator.retileAll()
        h.writer.reject(id)
        h.desktop.moveExternally(id, to: Rect(x: 2000, y: 0, width: 640, height: 480))
        let before = h.log.diagnostics.count

        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 1, "the window never came back, so the count must say so")
        let errors = h.log.diagnostics.dropFirst(before).filter { $0.level == .error }
        #expect(errors.count == 1, "exactly one error for the one window that did not come back")
        #expect(errors.first?.fields[DiagnosticField.window] == "\(id.rawValue)",
                "the report must name the window, or the user cannot act on it")
    }

    // MARK: - 5. 系统不让碰的辅助面不算"没复原"

    /// 真机第一次验证时冒出来的形态：`AutoFill`（`com.apple.SafariPlatformSupport.Helper`，
    /// pid 70624）有一块 `312x237 at (1919,1463)` 的 layer-0 窗口。它永远在屏外、也永远不该被搬——
    /// 它在 `AXWindows` 里根本不存在，`place` 只会抛 `windowNotFound`，于是 `spool quit` 报
    /// `window write refused | reason=Window with WindowID(10538) was not found.` 加一条
    /// `graceful restore incomplete`。
    ///
    /// 那条消息还是**假的**：窗口明明还在，只是没有可访问性元素。名单放宽之后，报告不能跟着变成
    /// "看见屏外就报" —— 没有写入手段的窗口既救不回来，用户也无法对这条报告做任何事。
    ///
    /// 与上面第 4 条的区别必须保住：可写而被系统拒绝的窗口照报不误（那是真的没回来）。
    @Test("a system helper window that cannot be addressed is not reported as unrestored")
    @MainActor
    func unaddressableHelperWindowIsNotReported() {
        let h = Self.harness()
        let helper: WindowID = 10_538

        let (live, limits) = Self.window(
            helper,
            frame: Rect(x: 200, y: 100, width: 312, height: 237),
            title: "AutoFill"
        )
        h.desktop.insert(live, limits: limits)

        // 仍然要让它先被纳管：这条用例要钉的是 `isWorthRestoring` 里那条"位置不可写"的判据，
        // 不是"不归我们管"。不纳管的话它会先被成员身份挡掉，那条判据就没人验了。
        h.coordinator.retileAll()
        h.desktop.moveExternally(helper, to: Rect(x: 1919, y: 1463, width: 312, height: 237))
        h.desktop.makeUnaddressable(helper)

        let before = h.log.diagnostics.count
        let writesBefore = h.log.writes.count
        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 0,
                "a window with no accessibility element has no write path, so it is not an unrestored window")
        #expect(h.log.diagnostics.count == before,
                "reporting a window that does exist as `not found` is a false message, not a diagnostic")
        #expect(Self.placeWrites(h.log, for: helper, since: writesBefore) == 0,
                "there is nothing to write to, so no write may be attempted")
    }

    // MARK: - 6. 应用被隐藏（Cmd+H）的窗口不救

    /// 被 Cmd+H 藏起来的应用，它的窗口几何上确实在屏外（用户藏它之前就停在那里），但把它搬回屏幕
    /// 中央是错的：用户看不见它，是因为他自己把整个应用藏了，取消隐藏之后窗口该回原位。
    ///
    /// 这条判据的输入必须来自读数侧（`LiveWindow.isHidden`）。以前两处各自构造
    /// `NSRunningApplication` 问一次，ADR-0008 不许核心模块这么干，所以夹具从"假读数给出的事实"
    /// 这一侧表达同一个场景。
    @Test("a window whose application is hidden is not restored")
    @MainActor
    func hiddenApplicationWindowIsNotRestored() {
        let h = Self.harness()
        let id: WindowID = 5_600_701

        let (live, limits) = Self.window(
            id,
            frame: Rect(x: 200, y: 100, width: 700, height: 500),
            title: "Hidden app"
        )
        h.desktop.insert(live, limits: limits)
        h.coordinator.retileAll()
        h.desktop.moveExternally(id, to: Rect(x: 2000, y: 100, width: 700, height: 500))
        h.desktop.setHidden(true, for: id)

        let before = h.log.diagnostics.count
        let writesBefore = h.log.writes.count
        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 0, "a hidden application's window is not unrestored, it is out of sight on purpose")
        #expect(Self.placeWrites(h.log, for: id, since: writesBefore) == 0,
                "writing geometry to a hidden application would put the window somewhere odd when it reappears")
        #expect(h.log.diagnostics.count == before, "leaving it alone is not something to report")
    }

    // MARK: - 7. 不归我们管的屏外窗口一次都不写

    /// 范围泄漏的钉子：一扇从未被 Spool 纳管过、停在屏外的窗口，`gracefulRestore()` 不许碰它。
    ///
    /// 名单第 2 条原先只有几何判据，于是任何应用自己摆在屏外的窗口都会在 `spool quit` 时被拽到
    /// 主屏中央。10 号票的范围原文是"所有屏幕外的**受管**窗口"，这条用例就是那句话的断言。
    ///
    /// 判据必须是成员身份（`classCache`）而不是重新分类一次：分类器在 `isOnScreen == false` 时
    /// 直接答 `.ignored`，而"在屏外"正是我们要找的条件。所以夹具刻意让它**从未**进入分类缓存。
    @Test("a window we never managed is not restored even when it sits offscreen")
    @MainActor
    func unmanagedOffscreenWindowIsNotRestored() {
        let h = Self.harness()

        // 先让一个我们自己的窗口被纳管：它证明这一趟复原本来就有事可做（名单不是空的）。
        let managedID: WindowID = 5_600_602
        let (managedLive, managedLimits) = Self.window(
            managedID,
            frame: Rect(x: 100, y: 100, width: 700, height: 500),
            title: "Ours"
        )
        h.desktop.insert(managedLive, limits: managedLimits)
        h.coordinator.retileAll()

        // 陌生窗口在布局之后才出现，并且**从不**被纳管：它不在分类缓存里，也不在树里。
        // 顺序不能反——`retileAll()` 会枚举当时的全部窗口，先插进来就等于把它纳管了。
        let stranger: WindowID = 5_600_601
        let (live, limits) = Self.window(
            stranger,
            frame: Rect(x: 2000, y: 100, width: 700, height: 500),
            title: "Somebody else's window"
        )
        h.desktop.insert(live, limits: limits)

        let before = h.log.diagnostics.count
        let writesBefore = h.log.writes.count
        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 0, "nothing we manage is offscreen, so nothing is unrestored")
        #expect(Self.placeWrites(h.log, for: stranger, since: writesBefore) == 0,
                "a window we never managed must not be pulled to the centre of the screen")
        #expect(h.desktop.window(stranger)?.frame == Rect(x: 2000, y: 100, width: 700, height: 500),
                "the window must stay exactly where its application put it")
        #expect(h.log.diagnostics.count == before, "not touching it is not something to report")
    }
}
