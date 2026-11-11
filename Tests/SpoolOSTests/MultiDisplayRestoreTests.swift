import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 多显示器："在不在用户看得见的地方"要对**每一块**屏判断，落点仍然只有目标屏那一处。
///
/// 被钉住的缺陷：`orphanRescue()` 与 `gracefulRestore()` 原先只取
/// `ScreenGeometry.target(in:).visibleFrame` 这一块屏的可用区域，然后拿它当"屏内"的唯一答案。
/// 接上第二块屏之后，副屏上的每个窗口都被判成屏外——退出时被搬到主屏中央。
///
/// 名单只有替身窗口时看不见这个缺陷（替身永远立在目标屏上），10 号把名单放宽到几何之后它才是
/// 真缺陷。所以这三条用例各自都要能在"退回只取一块屏"时变红：副屏上的窗口会落进名单、被写入、
/// 被搬到主屏，而断言全是"一次写入都没有"。
///
/// Tracing:
/// - `Sources/SpoolCore/Runtime/SafetyRestorer.swift` — `screenAreas()`、`isOffscreen(_:in:)`、
///   `windowLanded(in:windowID:)`。
/// - `.scratch/standin-spaces/issues/10-restore-misses-tiled-windows.md` — 名单按几何取。
@Suite("A window on another display is not offscreen")
struct MultiDisplayRestoreTests {

    // MARK: - Fixture

    /// 主屏：引擎坐标原点那一块，`ScreenGeometry.target` 因为 `isActive` 选中它。
    private static let main = Rect(x: 0, y: 0, width: 1000, height: 800)

    /// 副屏接在主屏右边，所以它的原点 x 正好是主屏的 `maxX`。这样"只在主屏之外"与"真的哪块屏
    /// 都不在"是两个可以用坐标手算的不同位置。
    private static let second = Rect(x: 1000, y: 0, width: 1000, height: 800)

    /// 两块屏之外的那个矩形：x 超过两块屏的右边界。
    private static let offEveryDisplay = Rect(x: 2500, y: 100, width: 700, height: 500)

    /// 主屏的复原目标矩形，与实现同一算式：可见区域中点各减 350 / 250，700×500。
    private static let restoreRect = Rect(x: 150, y: 150, width: 700, height: 500)

    private static func display(_ id: String, _ bounds: Rect, active: Bool) -> DisplayInfo {
        let space = SpaceID(1)
        return DisplayInfo(
            id: DisplayID(id),
            frame: bounds,
            visibleFrame: bounds,
            menuBarHeight: 0,
            spaces: [space],
            currentSpace: space,
            name: id,
            isActive: active
        )
    }

    private static func window(
        _ id: WindowID,
        frame: Rect,
        title: String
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
        return (live, WindowLimits(minWidth: 100, minHeight: 100))
    }

    @MainActor
    private struct Harness {
        let coordinator: TilingCoordinator
        let desktop: FakeDesktop
        let log: OrderedEventLog
    }

    /// 两台显示器、一整台引擎。主屏是活动屏，于是落点（主屏中央）与判据（两块屏）能分开验证。
    ///
    /// 截图也必须注入假的：真的 `SystemCapture` 在这台机器上交不出权限，会给停放中的窗口报一条
    /// 缺权限的 `error`，混进"复原不产生诊断"的断言里。
    @MainActor
    private static func harness() -> Harness {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        let capture = FakeCapture(log: log)
        desktop.setDisplays([
            display("main", main, active: true),
            display("second", second, active: false),
        ])
        let coordinator = TilingCoordinator(
            config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            capture: capture
        )
        return Harness(coordinator: coordinator, desktop: desktop, log: log)
    }

    /// 基线之后的复原写入（`place`）数量。
    ///
    /// 不能数全部：`retileAll()` 本身就在摆窗口，那是装配而不是复原。所以要一个基线，只数之后发生的。
    private static func placeWrites(
        _ log: OrderedEventLog,
        for id: WindowID,
        since baseline: Int
    ) -> Int {
        log.writes.dropFirst(baseline).filter { $0.windowID == id && $0.kind == .place }.count
    }

    /// 让这些窗口先真的被引擎纳管（于是它们在分类缓存里、布局账上），**之后**再把它们各挪到 `frame`。
    ///
    /// 两段顺序不能反，一次 `retileAll()` 也不能拆成每窗一次：第二次布局会把第一次挪走的窗口重新
    /// 摆回主屏的容器里，夹具自己就把"它在副屏上"这个前提毁掉了。
    ///
    /// `moveExternally` 表达的正是"用户/应用把它放在那里"：布局认定它还在位、不会重写它。
    @MainActor
    private static func manageAndMove(_ h: Harness, _ placements: [(windowID: WindowID, frame: Rect, title: String)]) {
        for placement in placements {
            let (live, limits) = window(
                placement.windowID,
                frame: Rect(x: 100, y: 100, width: 700, height: 500),
                title: placement.title
            )
            h.desktop.insert(live, limits: limits)
        }
        h.coordinator.retileAll()
        for placement in placements {
            h.desktop.moveExternally(placement.windowID, to: placement.frame)
        }
    }

    // MARK: - 1. 副屏上的窗口不参与复原

    /// 一扇正常摆在副屏上的窗口：退出时一次写入都没有，也不产生诊断。
    ///
    /// 退回"只取目标屏"时它会变成名单第 2 条的候选（`frame.x >= 主屏.maxX - 5`），被写到主屏中央，
    /// 所以断言落在"没有写入"而不只是"没有诊断"。
    @Test("a window on the second display is never written to and reported on not at all")
    @MainActor
    func secondDisplayWindowIsLeftAlone() {
        let h = Self.harness()
        let id: WindowID = 7_000_101

        Self.manageAndMove(h, [(id, Rect(x: 1100, y: 100, width: 700, height: 500), "On the other display")])
        let before = h.log.diagnostics.count
        let writesBefore = h.log.writes.count

        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 0, "the window is visible on the second display, so nothing is left offscreen")
        #expect(Self.placeWrites(h.log, for: id, since: writesBefore) == 0,
                "a window on the second display must not be pulled to the main display's centre")
        #expect(h.log.diagnostics.count == before, "a restore where nothing is wrong reports nothing")
        #expect(h.desktop.window(id)?.frame == Rect(x: 1100, y: 100, width: 700, height: 500),
                "the window must stay exactly where the user and the application put it")
    }

    // MARK: - 2. 副屏窗口 + 真的哪块屏都不在的窗口：只复原后者

    /// 两条候选并存时必须只动一个：副屏上那个不碰，两个屏都装不下的那个搬到主屏中央。
    ///
    /// 这一条是第 1 条的正向对照：只有一条"没有写入"的断言时，名单为空也能让它变绿。
    @Test("only the window off every display is restored")
    @MainActor
    func onlyWindowOffEveryDisplayIsRestored() {
        let h = Self.harness()
        let onSecond: WindowID = 7_000_201
        let offAll: WindowID = 7_000_202

        Self.manageAndMove(h, [
            (onSecond, Rect(x: 1100, y: 100, width: 700, height: 500), "Second display"),
            (offAll, Self.offEveryDisplay, "Off every display"),
        ])
        let writesBefore = h.log.writes.count

        let unrestored = h.coordinator.gracefulRestore()

        #expect(unrestored == 0, "both windows are visible when the restore returns")
        #expect(Self.placeWrites(h.log, for: onSecond, since: writesBefore) == 0,
                "the window on the second display is already visible and must not be touched")
        #expect(Self.placeWrites(h.log, for: offAll, since: writesBefore) > 0,
                "the window no display shows must still be moved back, otherwise this test proves nothing")
        #expect(h.desktop.window(offAll)?.frame == Self.restoreRect,
                "the rescue target is still the centre of the target display")
    }

    // MARK: - 3. 孤儿召回用同一条判据

    /// `orphanRescue()` 与 `gracefulRestore()` 共用同一套屏外判定，所以这里也要有反面证据：
    /// 副屏上的窗口不是孤儿，不许被救到主屏中央。
    ///
    /// 诚实标注一处夹具限制：`retileAll()` 之后布局已经把这个窗口记成"在位"，跟着它的
    /// `parksRealWindow` 为假，所以这条用例走的不是"几何被判成屏外"那条分支。真正的钉子在上面的
    /// 第 1、2 条（它们正是"退回只取一块屏"时会红的那两条）；这条守的是另一条不变量——召回不能因为
    /// 窗口不在目标屏上就把它当孤儿，且 `orphanRescue` 的屏外判据与复原共用同一个集合。
    @Test("orphan rescue leaves a window on another display alone")
    @MainActor
    func orphanRescueLeavesSecondDisplayWindowAlone() {
        let h = Self.harness()
        let id: WindowID = 7_000_301

        Self.manageAndMove(h, [(id, Rect(x: 1100, y: 100, width: 700, height: 500), "Second display")])
        let writesBefore = h.log.writes.count

        let outcome = h.coordinator.orphanRescue()

        #expect(outcome.offscreen == 0, "a window the user can see on the second display is not an orphan")
        #expect(outcome.moved == 0, "nothing may be pulled back to the main display's centre")
        #expect(Self.placeWrites(h.log, for: id, since: writesBefore) == 0, "the rescue wrote nothing for it")
        #expect(h.desktop.window(id)?.frame == Rect(x: 1100, y: 100, width: 700, height: 500),
                "the window must stay where it was")
    }
}
