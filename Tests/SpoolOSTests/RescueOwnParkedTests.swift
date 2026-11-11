import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 屏外窗口的两个来源，以及两种来源各自的后果。
///
/// 第一种来源是**我们自己的四态渲染**：State 3 / State 4 把真实窗口停在 `offscreenCorner` 上，
/// 由替身顶替。它在几何上与"上个进程留下的孤儿"逐点相同，所以 `orphanRescue()` 原有的几何判据
/// 分不出来，运行期调 `spool rescue` 会把正在使用的窗口拉到屏幕中央、替身与真实窗口错位。
///
/// 第二种来源是**证据不足**：AX 读不到子角色时，`standardVisible` 会收录窗口，分类器按
/// `nilSubroleNeverTiled` 把它判成浮动。子角色后来读到了，分类结果会改判成平铺，但
/// `FloatingLayer.invalidate` 原先只清分类缓存、不清 `order`，于是窗口永远进不了树——它在浮动层
/// 里看起来就像用户自己浮动的。
///
/// Tracing:
/// - `Sources/SpoolCore/Runtime/SafetyRestorer.swift` — `orphanRescue()` 的排除判据。
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — `LayoutEffect.parksRealWindow`。
/// - `Sources/SpoolCore/Floating/FloatingLayer.swift` — `invalidate` 的语义。
/// - `Sources/SpoolCore/Runtime/WindowModel.swift` — `reconcileMembership` 与 `tilingCandidates`。
/// - `.scratch/standin-spaces/issues/05-rescue-hits-our-own-parked-windows.md` — 测试一节。
@Suite("Orphan rescue leaves our own parked windows alone")
struct RescueOwnParkedTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    /// 屏外落点：判定条件是 `frame.x >= screenBounds.maxX - 5`，这里给足余量。
    private static let parkedOffscreen = Rect(x: 2000, y: 0, width: 640, height: 480)

    /// `orphanRescue()` 使用的召回矩形：屏幕中央的 600×400。
    ///
    /// 断言"没有对屏外窗口发过拉到屏幕中央的写入"时用它，而不是只数写入次数：布局本身会为在屏窗口
    /// 写位置，那次写入是正当的。
    private static let rescueRect = Rect(
        x: screen.midX - 300,
        y: screen.midY - 200,
        width: 600,
        height: 400
    )

    private static func window(
        _ id: WindowID,
        frame: Rect,
        title: String,
        subrole: String? = "AXStandardWindow",
        minHeight: Double? = nil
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
            subrole: subrole,
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, WindowLimits(minWidth: 100, minHeight: minHeight))
    }

    private static func display(space: SpaceID = SpaceID(1)) -> DisplayInfo {
        DisplayInfo(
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

    @MainActor
    private static func coordinator(
        desktop: FakeDesktop,
        writer: FakeWindowWriter,
        diagnostics: FakeDiagnostics,
        presenter: FakeStandInPresenter
    ) -> TilingCoordinator {
        TilingCoordinator(
            config: config,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            standIns: presenter
        )
    }

    // MARK: - 1. State 3 的窗口不是孤儿

    /// 这条是缺陷本体：树里放两个窗口，其中一个的容器比它的最小高度还矮，布局因此把它降级成
    /// State 3、把真实窗口停到 `offscreenCorner`。此后调 `orphanRescue()` 不许碰它。
    ///
    /// 改动之前这条测试是红的：`moved` 是 1，日志里有对那个窗口的 `place` 写入把真实窗口拉到屏幕
    /// 中央，而替身仍立在原容器上，用户看到的是两块东西对不上。
    @Test("a State 3 window is not an orphan, and rescue leaves it parked")
    @MainActor
    func stateThreeWindowIsNotAnOrphan() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([Self.display()])

        // 第一个窗口撑满屏幕后，第二个按长边切走一半：容器高度远小于它的 900pt 最小高度，
        // 于是它必然被降级成 State 3，真实窗口被停到屏外。
        let roomy: WindowID = 5_800_001
        let tooTall: WindowID = 5_800_002
        let (roomyLive, roomyLimits) = Self.window(
            roomy,
            frame: Rect(x: 12, y: 12, width: 400, height: 300),
            title: "Roomy"
        )
        let (tooTallLive, tooTallLimits) = Self.window(
            tooTall,
            frame: Rect(x: 500, y: 12, width: 400, height: 500),
            title: "Too tall for its container",
            minHeight: 900
        )
        desktop.insert(roomyLive, limits: roomyLimits)
        desktop.insert(tooTallLive, limits: tooTallLimits)

        let coordinator = Self.coordinator(
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            presenter: presenter
        )
        coordinator.retileAll()

        // 前提：布局真的把它停到了屏外，且它此刻确实报着屏外几何。
        let parkedFrame = try? #require(desktop.window(tooTall)?.frame)
        #expect(parkedFrame.map { $0.x >= Self.screen.maxX - 5 } == true,
                "the layout must have parked the State 3 window offscreen")
        #expect(log.standIns.contains { $0.windowID == tooTall && $0.kind == .present(.snapshot(nil)) },
                "State 3 must stand a snapshot proxy in for it")

        let writesBeforeRescue = log.writes.count
        let outcome = coordinator.orphanRescue()

        #expect(outcome.offscreen == 0, "our own parked window is not a rescue candidate")
        #expect(outcome.moved == 0, "nothing may be pulled back to the screen centre")
        // 写入数与召回前一致：这一趟没有为任何窗口写过一个字节。
        //
        // 不能写成"没有对那个窗口的 place 写入"——后台截图 worker 会对停放中的窗口写一次尺寸
        // （原点不变，只把尺寸调成拍摄比例），那是一次正当的写入，与召回无关。
        #expect(log.writes.count == writesBeforeRescue, "the rescue wrote nothing at all")
        #expect(!log.writes.contains { $0.kind == .place && $0.frame == Self.rescueRect },
                "nothing may be moved to the rescue rectangle")
        #expect(!log.diagnostics.contains {
            $0.message == "window rescued from offscreen" && $0.fields[DiagnosticField.window] == "\(tooTall.rawValue)"
        }, "no rescue may be reported for our own parked window")

        // 与几何无关的旁证：它停着的位置由 `orphanRescue()` 之后的读数再次确认。
        #expect(desktop.window(tooTall)?.frame == parkedFrame, "the parked window stayed exactly where it was")
    }

    // MARK: - 2. 真的孤儿仍被救（1 的对照组）

    /// 排除 State 3 不许把救援本身关掉：一个本进程从未布局过、又停在屏外的窗口必须被拉回来。
    @Test("a window this run never laid out is still rescued")
    @MainActor
    func genuineOrphanIsStillRescued() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([Self.display()])

        // 既不在树里、也不在浮动层，更没有布局记录：这正是上个进程异常中止留下的形状。
        let orphan: WindowID = 5_800_011
        let (orphanLive, orphanLimits) = Self.window(
            orphan,
            frame: Self.parkedOffscreen,
            title: "Left behind by the previous run"
        )
        desktop.insert(orphanLive, limits: orphanLimits)

        let coordinator = Self.coordinator(
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            presenter: presenter
        )
        let outcome = coordinator.orphanRescue()

        #expect(outcome.offscreen == 1, "an unmanaged window sitting offscreen is a rescue candidate")
        #expect(outcome.moved == 1, "and the write must succeed")
        #expect(log.writes.contains { $0.windowID == orphan && $0.kind == .place && $0.frame == Self.rescueRect },
                "the orphan must be pulled back to the rescue rectangle")
        #expect(log.diagnostics.contains { $0.message == "window rescued from offscreen" },
                "the rescue must leave the same evidence it always left")
    }
}

/// 证据不足的浮动窗口在证据到达之后回到树里，而用户主动浮动的不动。
///
/// 这两条必须成对存在。只修前者就等于用"证据到达就回树"覆盖用户的手动选择：`toggleFloating()`
/// 之后窗口的 subrole 也是 `AXStandardWindow`，两种浮动在分类器眼里一模一样，区别只在**是谁让它
/// 浮动的**——这一层区分只能由 `FloatingLayer.invalidate` 的语义来保住（只有真正重读子角色时才
/// 触发失效），不能由"每趟重判浮动层里的每个窗口"来猜。
///
/// Tracing:
/// - `Sources/SpoolCore/Floating/FloatingLayer.swift` — `invalidate` 清缓存与成员。
/// - `Sources/SpoolCore/Floating/ManagedWindows.swift` — `classify` 的子角色变化检测。
/// - `Sources/SpoolCore/Runtime/WindowModel.swift` — `reconcileMembership`、`toggleFloating`。
/// - `.scratch/standin-spaces/issues/05-rescue-hits-our-own-parked-windows.md` — 测试三、四。
@Suite("A float returns to the tree only when its subrole becomes readable")
struct FloatReclassificationTests {

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    private static func window(
        _ id: WindowID,
        subrole: String?,
        frame: Rect = Rect(x: 100, y: 100, width: 600, height: 400)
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
            subrole: subrole,
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, WindowLimits(minWidth: 100, minHeight: 100))
    }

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

    /// 对账与层间切换都发生在 `WindowModel` 上，所以这里直接用它而不是整个协调器：
    /// `TilingCoordinator.start()` 与 `syncWindows()` 都会先问 macOS 当前是哪个 Space，
    /// 而这两条测试要断言的只是"对账之后窗口在哪一层"。
    @MainActor
    private static func model(
        desktop: FakeDesktop,
        writer: FakeWindowWriter,
        presenter: FakeStandInPresenter,
        diagnostics: FakeDiagnostics
    ) -> WindowModel {
        WindowModel(
            config: config,
            desktop: desktop,
            writer: writer,
            standIns: presenter,
            diagnostics: diagnostics
        )
    }

    // MARK: - 3. 子角色从 nil 变成可读 → 回到树里

    /// 缺陷本体：02 号之后这些窗口不再被丢弃，而是进了浮动层；子角色读到之前无从判断它们是什么
    /// （`nilSubroleNeverTiled`），读到之后应当回到树里。
    ///
    /// 改动之前这条测试是红的：窗口的分类结果改了，但它仍在 `floatingLayer.order` 里，
    /// `WindowModel.tilingCandidates` 继续把它从可见窗口里减掉，于是它永远停在浮动层。
    @Test("a window whose subrole becomes readable moves from the floating layer into the tree")
    @MainActor
    func unreadableSubroleBecomingReadableReturnsToTheTree() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([Self.display()])

        // AX 答不出它是什么窗口：分类器只能按"不给平铺槽位"处理，于是它进浮动层。
        let id: WindowID = 5_800_021
        let (live, limits) = Self.window(id, subrole: nil)
        desktop.insert(live, limits: limits)

        let model = Self.model(
            desktop: desktop,
            writer: writer,
            presenter: presenter,
            diagnostics: diagnostics
        )

        #expect(model.reconcileMembership(), "a window seen for the first time is a membership change")
        #expect(model.managed.floatingLayer.order == [id], "an unreadable subrole must land in the floating layer")
        #expect(model.tree.allWindowIDs.isEmpty, "and must not be given a tiling slot")

        // AX 后来答得上来它是什么了。
        desktop.setSubrole("AXStandardWindow", for: id)

        #expect(model.reconcileMembership(), "leaving the floating layer is a membership change")
        #expect(model.tree.allWindowIDs == [id], "a readable standard window belongs in the tree")
        #expect(model.managed.floatingLayer.order.isEmpty, "and must not be left in the layer as well")
        #expect(model.managed.classCache[id] == .tiled)
    }

    // MARK: - 4. 用户主动浮动的窗口不被子角色重读搬回树里（3 的对照组）

    /// 3 的对照组。用户用 `toggleFloating()` 把窗口放进浮动层之后，它的 subrole 同样是
    /// `AXStandardWindow`、`isResizable` 同样为真——分类器再也分不出它与"证据刚到达"的那种浮动。
    /// 能分出的是失效的触发条件：只有子角色真的变了才会重判，用户的选择本身不是一次子角色变化。
    ///
    /// 没有这条，3 的修法就是"用证据到达覆盖用户的手动选择"。
    @Test("a window the user floated stays floating across reconciliation")
    @MainActor
    func userFloatedWindowStaysFloating() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([Self.display()])

        let id: WindowID = 5_800_031
        let (live, limits) = Self.window(id, subrole: "AXStandardWindow")
        desktop.insert(live, limits: limits)

        let model = Self.model(
            desktop: desktop,
            writer: writer,
            presenter: presenter,
            diagnostics: diagnostics
        )

        #expect(model.reconcileMembership(), "the window arrives first")
        #expect(model.tree.allWindowIDs == [id], "a readable standard window is tiled on arrival")

        // 用户按了 `toggleFloating`：焦点在树里，于是这一下把窗口移进浮动层。
        #expect(model.toggleFloating(focusedAt: .none) == .becameFloating(id))
        #expect(model.managed.floatingLayer.order == [id])
        #expect(model.tree.allWindowIDs.isEmpty)

        // 之后每一趟对账都会重跑分类：子角色没变，用户的选择必须留着。
        #expect(model.reconcileMembership() == false, "nothing joined or left the Space")
        #expect(model.managed.floatingLayer.order == [id], "the user's float must not be dragged back into the tree")
        #expect(model.tree.allWindowIDs.isEmpty, "the tree must stay empty")
    }
}
